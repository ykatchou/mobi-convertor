module I18n exposing (Lang(..), Texts, code, fromCode, other, texts)

{-| Les langues et tous les textes de l'interface. Un record par langue : le
compilateur refuse une traduction oubliée.
-}


type Lang
    = En
    | Fr


code : Lang -> String
code lang =
    case lang of
        En ->
            "en"

        Fr ->
            "fr"


{-| Tout ce qui n'est pas du français donne l'anglais.
-}
fromCode : String -> Lang
fromCode raw =
    if raw == "fr" then
        Fr

    else
        En


other : Lang -> Lang
other lang =
    case lang of
        En ->
            Fr

        Fr ->
            En


type alias Texts =
    { title : String
    , tagline : String
    , switchLanguage : String
    , languageNavigation : String
    , localTitle : String
    , localFiles : String
    , localArxiv : String
    , localNothing : String
    , linkLabel : String
    , pickFile : String
    , pickHint : String
    , removeFile : String
    , manyFiles : String -> Int -> String
    , tableImages : String
    , tableImagesHint : String
    , convert : String
    , converting : String
    , progressLabel : String
    , step : Int -> Int -> String
    , stop : String
    , ready : String
    , download : String
    , advice : String
    , toCheck : String
    , restart : String
    , megabytes : Int -> Int -> String
    , footer : String
    , sourceCode : String
    , nothingChosen : String
    , onlyArxiv : String
    , progress : String -> String -> String
    , warning : String -> String -> String
    , error : String -> String -> String
    }


texts : Lang -> Texts
texts lang =
    case lang of
        En ->
            english

        Fr ->
            french


{-| « 12/85 » devient « 12 sur 85 ».
-}
counted : String -> String -> String
counted of_ =
    String.replace "/" of_


english : Texts
english =
    { title = "Read scientific papers on your e-reader"
    , tagline = "Turn an arXiv paper, a PDF, a web page or LaTeX sources into an EPUB book whose text fits your screen."
    , switchLanguage = "Français"
    , languageNavigation = "Language"
    , localTitle = "Everything stays in your browser"
    , localFiles = "Your files are never uploaded. The conversion runs entirely on this device."
    , localArxiv = "If you paste an arXiv link, your browser downloads that paper directly from arxiv.org. Nothing else is contacted."
    , localNothing = "No account, no cookies, no tracking."
    , linkLabel = "arXiv link or number"
    , pickFile = "Open a file"
    , pickHint = "Or drop it here: PDF, HTML, LaTeX, .zip or .tar.gz"
    , removeFile = "Remove"
    , manyFiles = \first rest -> first ++ " and " ++ String.fromInt rest ++ " more"
    , tableImages = "Turn tables into images"
    , tableImagesHint = "Useful if your e-reader breaks tables. Their text will no longer follow your font size, and their links will not work."
    , convert = "Convert"
    , converting = "Converting on your device"
    , progressLabel = "Progress"
    , step = \n percent -> "Step " ++ String.fromInt n ++ " of 4, " ++ String.fromInt percent ++ "%"
    , stop = "Stop"
    , ready = "Your book is ready"
    , download = "Download"
    , advice = "Copy the file to your e-reader. For a Kindle, use Send to Kindle, which uploads the book to Amazon."
    , toCheck = "Worth checking in the book"
    , restart = "Convert another paper"
    , megabytes = \whole tenth -> String.fromInt whole ++ "." ++ String.fromInt tenth ++ " MB"
    , footer = "Free software, GPL version 3 or later"
    , sourceCode = "Source code"
    , nothingChosen = "Paste an arXiv link or open a file."
    , onlyArxiv = "Only arXiv links work here. For another site, save the paper, then open the file."
    , progress =
        \key detail ->
            case key of
                "engine" ->
                    "Loading the converter, " ++ detail ++ " MB"

                "open" ->
                    "Opening the file"

                "download" ->
                    "Downloading from arXiv"

                "pdf" ->
                    "Reading the PDF, page " ++ counted " of " detail

                "latex" ->
                    "Reading the LaTeX sources"

                "layout" ->
                    "Laying out figures and equations"

                "figures" ->
                    "Preparing figure " ++ counted " of " detail

                "equations" ->
                    "Drawing equation " ++ counted " of " detail

                "writing" ->
                    "Writing the book"

                _ ->
                    "Getting ready"
    , warning =
        \key detail ->
            case key of
                "unknownCommands" ->
                    "Unknown LaTeX commands were skipped: " ++ detail

                "tables" ->
                    "Tables that could not be turned into images: " ++ detail

                "figures" ->
                    "Missing figures: " ++ detail

                _ ->
                    "The LaTeX conversion stopped early, so the end of the book may be missing."
    , error =
        \key detail ->
            case key of
                "offline" ->
                    "arXiv did not return this paper. Check the number and your connection, then try again."

                "notFound" ->
                    "arXiv does not know this paper. Check the number."

                "http" ->
                    "arXiv refused the download (code " ++ detail ++ "). Try again in a few minutes."

                "badLink" ->
                    "This is not an arXiv paper. Expected something like arxiv.org/abs/1706.03762"

                "unreadable" ->
                    "The browser could not read this file. Open it again."

                "scanned" ->
                    "This PDF holds no text, probably because its pages were scanned. It cannot be converted."

                "badPdf" ->
                    "This PDF cannot be read. It may be damaged or password-protected."

                "noMainTex" ->
                    "No main LaTeX file found. Add the .tex file that contains \\documentclass."

                "badFormat" ->
                    "This file type is not supported. Use PDF, HTML, LaTeX, .zip or .tar.gz."

                "empty" ->
                    "No text was found in this document."

                "latex" ->
                    "These LaTeX sources cannot be converted. Try the PDF of the paper."

                "memory" ->
                    "This paper needs more memory than the browser allows. Try its PDF."

                "engine" ->
                    "The converter could not be loaded. Reload the page, then try again."

                _ ->
                    "The conversion failed on this document. Try another version, such as the PDF."
    }


french : Texts
french =
    { title = "Lire un article scientifique sur liseuse"
    , tagline = "Transformez un article arXiv, un PDF, une page web ou des sources LaTeX en un livre EPUB dont le texte s’adapte à l’écran."
    , switchLanguage = "English"
    , languageNavigation = "Langue"
    , localTitle = "Tout reste dans votre navigateur"
    , localFiles = "Vos fichiers ne sont envoyés nulle part. La conversion se fait entièrement sur cet appareil."
    , localArxiv = "Si vous collez un lien arXiv, votre navigateur télécharge l’article directement depuis arxiv.org. Rien d’autre n’est contacté."
    , localNothing = "Ni compte, ni cookies, ni pistage."
    , linkLabel = "Lien ou numéro arXiv"
    , pickFile = "Ouvrir un fichier"
    , pickHint = "Ou déposez-le ici : PDF, HTML, LaTeX, .zip ou .tar.gz"
    , removeFile = "Retirer"
    , manyFiles =
        \first rest ->
            first
                ++ (if rest == 1 then
                        " et un autre fichier"

                    else
                        " et " ++ String.fromInt rest ++ " autres fichiers"
                   )
    , tableImages = "Transformer les tableaux en images"
    , tableImagesHint = "Utile si votre liseuse casse les tableaux. Leur texte ne suivra plus la taille de police choisie, et leurs liens ne marcheront pas."
    , convert = "Convertir"
    , converting = "Conversion sur votre appareil"
    , progressLabel = "Avancement"
    , step = \n percent -> "Étape " ++ String.fromInt n ++ " sur 4, " ++ String.fromInt percent ++ " %"
    , stop = "Arrêter"
    , ready = "Votre livre est prêt"
    , download = "Télécharger"
    , advice = "Copiez le fichier sur la liseuse. Pour un Kindle, passez par Send to Kindle, qui envoie le livre à Amazon."
    , toCheck = "À vérifier dans le livre"
    , restart = "Convertir un autre article"
    , megabytes = \whole tenth -> String.fromInt whole ++ "," ++ String.fromInt tenth ++ " Mo"
    , footer = "Logiciel libre, GPL version 3 ou ultérieure"
    , sourceCode = "Code source"
    , nothingChosen = "Collez un lien arXiv ou ouvrez un fichier."
    , onlyArxiv = "Seuls les liens arXiv fonctionnent ici. Pour un autre site, enregistrez l’article, puis ouvrez le fichier."
    , progress =
        \key detail ->
            case key of
                "engine" ->
                    "Chargement du convertisseur, " ++ detail ++ " Mo"

                "open" ->
                    "Ouverture du fichier"

                "download" ->
                    "Téléchargement depuis arXiv"

                "pdf" ->
                    "Lecture du PDF, page " ++ counted " sur " detail

                "latex" ->
                    "Lecture des sources LaTeX"

                "layout" ->
                    "Mise en page des figures et des équations"

                "figures" ->
                    "Préparation de la figure " ++ counted " sur " detail

                "equations" ->
                    "Dessin de l’équation " ++ counted " sur " detail

                "writing" ->
                    "Écriture du livre"

                _ ->
                    "Préparation"
    , warning =
        \key detail ->
            case key of
                "unknownCommands" ->
                    "Commandes LaTeX inconnues, ignorées : " ++ detail

                "tables" ->
                    "Tableaux impossibles à transformer en images : " ++ detail

                "figures" ->
                    "Figures manquantes : " ++ detail

                _ ->
                    "La conversion LaTeX s’est interrompue : la fin du livre manque peut-être."
    , error =
        \key detail ->
            case key of
                "offline" ->
                    "arXiv n’a pas fourni cet article. Vérifiez le numéro et la connexion, puis réessayez."

                "notFound" ->
                    "arXiv ne connaît pas cet article. Vérifiez le numéro."

                "http" ->
                    "arXiv a refusé le téléchargement (code " ++ detail ++ "). Réessayez dans quelques minutes."

                "badLink" ->
                    "Ce n’est pas un article arXiv. Exemple attendu : arxiv.org/abs/1706.03762"

                "unreadable" ->
                    "Le navigateur n’a pas pu lire ce fichier. Ouvrez-le de nouveau."

                "scanned" ->
                    "Ce PDF ne contient pas de texte, sans doute parce que ses pages ont été numérisées. Il ne peut pas être converti."

                "badPdf" ->
                    "Ce PDF est illisible. Il est peut-être abîmé ou protégé par un mot de passe."

                "noMainTex" ->
                    "Aucun fichier LaTeX principal trouvé. Ajoutez le fichier .tex qui contient \\documentclass."

                "badFormat" ->
                    "Ce type de fichier n’est pas pris en charge. Utilisez un PDF, HTML, LaTeX, .zip ou .tar.gz."

                "empty" ->
                    "Aucun texte trouvé dans ce document."

                "latex" ->
                    "Ces sources LaTeX ne peuvent pas être converties. Essayez le PDF de l’article."

                "memory" ->
                    "Cet article demande plus de mémoire que le navigateur n’en autorise. Essayez son PDF."

                "engine" ->
                    "Le convertisseur n’a pas pu être chargé. Rechargez la page, puis réessayez."

                _ ->
                    "La conversion de ce document a échoué. Essayez une autre version, par exemple le PDF."
    }
