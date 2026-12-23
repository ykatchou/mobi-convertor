port module Main exposing (main)

import Browser
import Html exposing (..)
import Html.Attributes exposing (..)
import Html.Events exposing (..)
import I18n exposing (Lang, Texts)
import Json.Decode as D
import Json.Encode as E


{-| Vers JavaScript : lancer ou arrêter une conversion.
-}
port send : E.Value -> Cmd msg


{-| Vers JavaScript : langue et titre du document, langue retenue pour la prochaine visite.
-}
port setLanguage : { code : String, title : String } -> Cmd msg


{-| Depuis JavaScript : avancement, résultat ou erreur.
-}
port receive : (D.Value -> msg) -> Sub msg



-- MODÈLE


type alias Model =
    { lang : Lang
    , link : String
    , files : Maybe Files
    , format : Format
    , dragging : Bool
    , stage : Stage
    }


{-| Les fichiers restent des objets JavaScript opaques : seul leur nom sert ici.
-}
type alias Files =
    { names : List String, raw : D.Value }


type Format
    = Mobi
    | Epub


type Stage
    = Choosing (Maybe Problem)
    | Working Progress
    | Done Book


{-| Un problème reste un code : il change de langue avec le reste de la page.
-}
type Problem
    = NothingChosen
    | OnlyArxiv
    | Reported Notice


{-| Message du convertisseur : un code à traduire et son détail.
-}
type alias Notice =
    { key : String, detail : String }


type alias Progress =
    { step : Int, percent : Int, notice : Notice }


type alias Book =
    { name : String, url : String, size : Int, warnings : List Notice }


init : String -> ( Model, Cmd Msg )
init saved =
    let
        lang =
            I18n.fromCode saved
    in
    ( { lang = lang, link = "", files = Nothing, format = Mobi, dragging = False, stage = Choosing Nothing }
    , announce lang
    )


announce : Lang -> Cmd msg
announce lang =
    setLanguage { code = I18n.code lang, title = (I18n.texts lang).title }



-- MISE À JOUR


type Msg
    = LanguageSwitched
    | LinkTyped String
    | FilesPicked Files
    | FilesRemoved
    | Dragging Bool
    | FormatPicked Format
    | Submitted
    | Cancelled
    | Restarted
    | Received Event


type Event
    = Advanced Progress
    | Finished Book
    | Failed Notice


update : Msg -> Model -> ( Model, Cmd Msg )
update msg model =
    case msg of
        LanguageSwitched ->
            let
                lang =
                    I18n.other model.lang
            in
            ( { model | lang = lang }, announce lang )

        LinkTyped s ->
            ( { model | link = s, stage = Choosing Nothing }, Cmd.none )

        FilesPicked files ->
            if List.isEmpty files.names then
                ( { model | dragging = False }, Cmd.none )

            else
                ( { model | files = Just files, dragging = False, stage = Choosing Nothing }, Cmd.none )

        FilesRemoved ->
            ( { model | files = Nothing, stage = Choosing Nothing }, Cmd.none )

        Dragging on ->
            ( { model | dragging = on }, Cmd.none )

        FormatPicked f ->
            ( { model | format = f }, Cmd.none )

        Submitted ->
            case source model of
                Ok value ->
                    ( { model | stage = Working { step = 1, percent = 0, notice = Notice "" "" } }
                    , send (E.object [ ( "type", E.string "convert" ), ( "source", value ), ( "format", E.string (extension model.format) ) ])
                    )

                Err why ->
                    ( { model | stage = Choosing (Just why) }, Cmd.none )

        Cancelled ->
            ( { model | stage = Choosing Nothing }, send (E.object [ ( "type", E.string "cancel" ) ]) )

        Restarted ->
            ( { model | link = "", files = Nothing, stage = Choosing Nothing }, Cmd.none )

        Received event ->
            case ( model.stage, event ) of
                ( Working _, Advanced p ) ->
                    ( { model | stage = Working p }, Cmd.none )

                ( Working _, Finished book ) ->
                    ( { model | stage = Done book }, Cmd.none )

                ( Working _, Failed why ) ->
                    ( { model | stage = Choosing (Just (Reported why)) }, Cmd.none )

                _ ->
                    -- Message tardif d'une conversion arrêtée.
                    ( model, Cmd.none )


source : Model -> Result Problem E.Value
source model =
    case model.files of
        Just files ->
            Ok (E.object [ ( "files", files.raw ) ])

        Nothing ->
            let
                link =
                    String.trim model.link
            in
            if link == "" then
                Err NothingChosen

            else if String.contains "://" link && not (String.contains "arxiv.org" link) then
                Err OnlyArxiv

            else
                Ok (E.object [ ( "link", E.string link ) ])


extension : Format -> String
extension f =
    case f of
        Mobi ->
            "mobi"

        Epub ->
            "epub"



-- DÉCODEURS


event_ : D.Decoder Event
event_ =
    D.field "type" D.string
        |> D.andThen
            (\t ->
                case t of
                    "progress" ->
                        D.map Advanced (D.map3 Progress (D.field "step" D.int) (D.field "percent" D.int) notice)

                    "done" ->
                        D.map Finished
                            (D.map4 Book
                                (D.field "name" D.string)
                                (D.field "url" D.string)
                                (D.field "size" D.int)
                                (D.field "warnings" (D.list notice))
                            )

                    _ ->
                        D.map Failed notice
            )


notice : D.Decoder Notice
notice =
    D.map2 Notice (D.field "code" D.string) (D.field "detail" D.string)


{-| `FileList` se lit comme un objet à clés numériques.
-}
files_ : D.Decoder Files
files_ =
    D.map2 Files
        (D.field "length" D.int
            |> D.andThen
                (\n ->
                    List.range 0 (n - 1)
                        |> List.map (\i -> D.at [ String.fromInt i, "name" ] D.string)
                        |> List.foldr (D.map2 (::)) (D.succeed [])
                )
        )
        D.value



-- VUE


view : Model -> Html Msg
view model =
    let
        t =
            I18n.texts model.lang
    in
    div
        [ classList [ ( "survol", model.dragging ) ]
        , dragOn "dragover" (D.succeed (Dragging True))
        , dragOn "dragleave" (D.succeed (Dragging False))
        , dragOn "drop"
            (case model.stage of
                Choosing _ ->
                    D.map FilesPicked (D.at [ "dataTransfer", "files" ] files_)

                _ ->
                    D.succeed (Dragging False)
            )
        ]
        [ viewHeader model.lang t
        , main_ [ class "conteneur" ]
            [ section [ class "intro" ]
                [ h1 [] [ text t.title ]
                , p [ class "accroche" ] [ text t.tagline ]
                ]
            , div [ class "atelier" ]
                [ case model.stage of
                    Choosing problem ->
                        chooser t model problem

                    Working p ->
                        working t p

                    Done book ->
                        done t book
                , promise t
                ]
            ]
        , footer [ class "pied" ]
            [ div [ class "lisere" ] []
            , div [ class "conteneur" ]
                [ p [] [ text t.footer ]
                , ul [ class "pied-liens" ]
                    [ li [] [ a [ href repository ] [ text t.sourceCode ] ]
                    , li [] [ a [ href (repository ++ "/releases") ] [ text t.commandLine ] ]
                    ]
                ]
            ]
        ]


repository : String
repository =
    "https://github.com/ykatchou/mobi-convertor"


viewHeader : Lang -> Texts -> Html Msg
viewHeader current t =
    let
        next =
            I18n.code (I18n.other current)
    in
    header [ class "entete" ]
        [ div [ class "conteneur entete-ligne" ]
            [ span [ class "logo" ] [ text "latex-to-epub" ]
            , nav [ class "nav", attribute "aria-label" t.languageNavigation ]
                [ button [ type_ "button", lang next, onClick LanguageSwitched ] [ text t.switchLanguage ] ]
            ]
        ]


promise : Texts -> Html msg
promise t =
    aside [ class "local", attribute "aria-labelledby" "local" ]
        [ h2 [ id "local" ] [ text t.localTitle ]
        , p [] [ strong [] [ text t.localFiles ] ]
        , p [] [ text t.localArxiv ]
        , p [] [ text t.localNothing ]
        ]


dragOn : String -> D.Decoder Msg -> Attribute Msg
dragOn name decoder =
    preventDefaultOn name (D.map (\m -> ( m, True )) decoder)


chooser : Texts -> Model -> Maybe Problem -> Html Msg
chooser t model problem =
    Html.form [ class "formulaire", onSubmit Submitted, novalidate True ]
        [ case model.files of
            Nothing ->
                div [ class "champ" ]
                    [ label [ for "link" ] [ text t.linkLabel ]
                    , input
                        [ id "link"
                        , type_ "text"
                        , attribute "inputmode" "url"
                        , value model.link
                        , onInput LinkTyped
                        , placeholder "arxiv.org/abs/1706.03762"
                        , autocomplete False
                        , spellcheck False
                        ]
                        []
                    ]

            Just _ ->
                text ""
        , case model.files of
            Nothing ->
                div [ class "depot" ]
                    [ input
                        [ id "file"
                        , class "visually-hidden"
                        , type_ "file"
                        , multiple True
                        , accept ".pdf,.html,.htm,.xhtml,.tex,.ltx,.zip,.gz,.tgz,.tar,.bib,.bbl,.sty,.cls,.bst,.png,.jpg,.jpeg,.svg"
                        , on "change" (D.map FilesPicked (D.at [ "target", "files" ] files_))
                        ]
                        []
                    , label [ for "file", class "bouton bouton-secondaire" ] [ text t.pickFile ]
                    , p [] [ text t.pickHint ]
                    ]

            Just files ->
                div [ class "choisi" ]
                    [ p [ class "fichier" ] [ text (summarize t files.names) ]
                    , button [ type_ "button", class "bouton bouton-secondaire", onClick FilesRemoved ] [ text t.removeFile ]
                    ]
        , fieldset [ class "filtre" ]
            [ legend [] [ text t.format ]
            , div [ class "segments" ]
                [ segment model.format Mobi "MOBI"
                , segment model.format Epub "EPUB"
                ]
            , p [ class "aide" ]
                [ text
                    (case model.format of
                        Mobi ->
                            t.mobiHint

                        Epub ->
                            t.epubHint
                    )
                ]
            ]
        , case problem of
            Just why ->
                p [ class "probleme", attribute "role" "alert" ] [ text (explain t why) ]

            Nothing ->
                text ""
        , button [ type_ "submit", class "bouton bouton-principal" ] [ text t.convert ]
        ]


segment : Format -> Format -> String -> Html Msg
segment current this name =
    button
        [ type_ "button"
        , attribute "aria-pressed"
            (if current == this then
                "true"

             else
                "false"
            )
        , onClick (FormatPicked this)
        ]
        [ text name ]


explain : Texts -> Problem -> String
explain t problem =
    case problem of
        NothingChosen ->
            t.nothingChosen

        OnlyArxiv ->
            t.onlyArxiv

        Reported { key, detail } ->
            t.error key detail


summarize : Texts -> List String -> String
summarize t names =
    case names of
        [ one ] ->
            one

        first :: rest ->
            t.manyFiles first (List.length rest)

        [] ->
            ""


working : Texts -> Progress -> Html Msg
working t p =
    section [ class "etat" ]
        [ h2 [ attribute "role" "status" ] [ text t.converting ]
        , Html.p [] [ text (t.progress p.notice.key p.notice.detail) ]
        , div
            [ class "barre"
            , attribute "role" "progressbar"
            , attribute "aria-label" t.progressLabel
            , attribute "aria-valuemin" "0"
            , attribute "aria-valuemax" "100"
            , attribute "aria-valuenow" (String.fromInt p.percent)
            ]
            [ div [ style "width" (String.fromInt p.percent ++ "%") ] [] ]
        , Html.p [ class "aide" ] [ text (t.step p.step p.percent) ]
        , button [ type_ "button", class "bouton bouton-secondaire", onClick Cancelled ] [ text t.stop ]
        ]


done : Texts -> Book -> Html Msg
done t book =
    section [ class "etat" ]
        [ h2 [ attribute "role" "status" ] [ text t.ready ]
        , p [ class "fichier" ] [ text (book.name ++ " (" ++ megabytes t book.size ++ ")") ]
        , div [ class "actions" ]
            [ a [ class "bouton bouton-principal", href book.url, download book.name ] [ text t.download ]
            , button [ type_ "button", class "bouton bouton-secondaire", onClick Restarted ] [ text t.restart ]
            ]
        , p [ class "aide" ]
            [ text
                (if String.endsWith ".mobi" book.name then
                    t.mobiAdvice

                 else
                    t.epubAdvice
                )
            ]
        , case warnings t book.warnings of
            [] ->
                text ""

            lines ->
                div []
                    [ h3 [] [ text t.toCheck ]
                    , ul [ class "reserves" ] (List.map (\line -> li [] [ text line ]) lines)
                    ]
        ]


{-| Les figures manquantes tiennent en une ligne.
-}
warnings : Texts -> List Notice -> List String
warnings t notices =
    let
        ( figures, others ) =
            List.partition (\n -> n.key == "figure") notices
    in
    List.map (\n -> t.warning n.key n.detail) others
        ++ (if List.isEmpty figures then
                []

            else
                [ t.warning "figures" (String.fromInt (List.length figures)) ]
           )


megabytes : Texts -> Int -> String
megabytes t bytes =
    let
        tenths =
            Basics.max 1 (round (toFloat bytes / 100000))
    in
    t.megabytes (tenths // 10) (modBy 10 tenths)



-- PROGRAMME


main : Program String Model Msg
main =
    Browser.element
        { init = init
        , update = update
        , view = view
        , subscriptions =
            \_ ->
                receive
                    (\v ->
                        case D.decodeValue event_ v of
                            Ok e ->
                                Received e

                            Err _ ->
                                Received (Failed (Notice "unknown" ""))
                    )
        }
