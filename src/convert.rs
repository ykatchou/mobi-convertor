//! Transforme le HTML de LaTeXML en XHTML simple, linéaire et découpé en chapitres.

use crate::epub::{Chapter, TocEntry};
use crate::figures::{Figure, Origin};
use crate::math::{self, MathBank, MathMode};
use crate::table;
use ego_tree::NodeRef;
use html_escape::{encode_double_quoted_attribute as attr, encode_text};
use regex::{Captures, Regex};
use scraper::{ElementRef, Html, Node, Selector};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Au-delà, un chapitre est réparti sur plusieurs fichiers : les liseuses peinent sur les gros.
const MAX_FILE: usize = 120_000;

pub struct Output {
    pub title: String,
    pub authors: Vec<String>,
    pub lang: String,
    pub chapters: Vec<Chapter>,
    pub figures: Vec<Figure>,
    /// Tableaux dessinés : (chemin, image).
    pub tables: Vec<(String, Vec<u8>)>,
    /// Tableaux qu'il n'a pas été possible de dessiner.
    pub plain_tables: usize,
}

struct Piece {
    level: u8,
    title: String,
    html: String,
    toc: Vec<(u8, String, String)>,
}

struct Conv<'a> {
    math: &'a mut MathBank,
    /// Identifiants réellement ciblés par un lien : les autres sont omis.
    refs: HashSet<String>,
    emitted: HashSet<String>,
    out: String,
    /// Titre en début de ligne (« Théorème 1. », « (i) ») à fondre dans le paragraphe suivant.
    runin: String,
    notes: Vec<(String, String)>,
    note_count: usize,
    pieces: Vec<Piece>,
    figures: Vec<Figure>,
    draw_tables: bool,
    tables: Vec<(String, Vec<u8>)>,
    plain_tables: usize,
    /// > 0 à l'intérieur d'un bloc ouvert, où l'on ne peut pas changer de fichier.
    nest: usize,
    chapters_mode: bool,
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}

fn has(e: ElementRef, class: &str) -> bool {
    e.value().classes().any(|c| c == class)
}

fn name<'a>(e: ElementRef<'a>) -> &'a str {
    e.value().name()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn skipped(e: ElementRef) -> bool {
    matches!(name(e), "script" | "style" | "nav" | "button" | "template" | "link" | "meta" | "head" | "footer" | "header" | "iframe" | "dialog" | "form")
        || ["ltx_rdf", "ltx_rule", "ltx_bib_cited", "ltx_listing_data", "ltx_pubnotes", "ltx_dates", "ltx_page_footer", "ltx_role_institutetext", "ltx_eqn_center_padleft", "ltx_eqn_center_padright"]
            .iter()
            .any(|c| has(e, c))
}

fn is_equation(e: ElementRef) -> bool {
    has(e, "ltx_eqn_table") || ((has(e, "ltx_equation") || has(e, "ltx_equationgroup")) && name(e) != "tr")
}

fn is_block(n: NodeRef<Node>) -> bool {
    let Some(e) = ElementRef::wrap(n) else { return false };
    match name(e) {
        "math" | "svg" => return false,
        "div" | "p" | "section" | "article" | "main" | "figure" | "figcaption" | "table" | "ul" | "ol" | "dl" | "li" | "dt" | "dd"
        | "blockquote" | "pre" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "hr" => return true,
        _ => {}
    }
    // Le contenu d'une note est sorti du flux par `note`.
    if has(e, "ltx_note") {
        return false;
    }
    has(e, "ltx_tabular") || has(e, "ltx_p") || is_equation(e) || e.children().any(is_block)
}

/// Texte seul (pour la table des matières), formules comprises.
fn text_of(e: ElementRef) -> String {
    fn go(e: ElementRef, s: &mut String) {
        for c in e.children() {
            match c.value() {
                Node::Text(t) => s.push_str(t),
                Node::Element(_) => {
                    let c = ElementRef::wrap(c).unwrap();
                    if name(c) == "math" {
                        s.push_str(&math::plain(c));
                    } else if name(c) == "br" {
                        s.push(' ');
                    } else if !skipped(c) && !has(c, "ltx_note") {
                        go(c, s);
                    }
                }
                _ => {}
            }
        }
    }
    let mut s = String::new();
    go(e, &mut s);
    squash(&s)
}

struct Cell {
    tag: &'static str,
    class: Vec<&'static str>,
    span: (usize, usize),
    inner: String,
    /// Largeur sans retour à la ligne, et largeur du plus long morceau insécable, en em.
    width: (f64, f64),
}

impl Cell {
    fn to_draw(&self, solid: bool) -> table::Cell {
        let has = |c| self.class.contains(&c);
        table::Cell {
            html: self.inner.clone(),
            header: self.tag == "th" || self.inner.is_empty(),
            solid,
            align: if has("ac") { table::Align::Center } else if has("ar") { table::Align::Right } else { table::Align::Left },
            top: has("bt"),
            bottom: has("bb"),
            cols: self.span.0,
            rows: self.span.1,
        }
    }
}

/// Largeur estimée d'une cellule, en em : la ligne entière, et son plus long morceau insécable.
fn extent(html: &str) -> (f64, f64) {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    static WIDTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[ "]width:([0-9.]+)em"#).unwrap());
    let (mut line, mut word, mut widest, mut longest) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut small = 0;
    let mut at = 0;
    let end = html.len();
    for (from, to) in TAG.find_iter(html).map(|m| (m.start(), m.end())).chain([(end, end)]) {
        for ch in html_escape::decode_html_entities(&html[at..from]).chars() {
            let w = if small > 0 { 0.36 } else { 0.52 };
            line += w;
            word = if ch.is_whitespace() { 0.0 } else { word + w };
            longest = longest.max(word);
        }
        let tag = &html[from..to];
        if tag.starts_with("<sub") || tag.starts_with("<sup") {
            small += 1;
        } else if tag == "</sub>" || tag == "</sup>" {
            small -= 1;
        } else if let Some(w) = tag.starts_with("<img").then(|| WIDTH.captures(tag)).flatten().and_then(|c| c[1].parse::<f64>().ok()) {
            line += w;
            word += w;
            longest = longest.max(word);
        } else if tag.starts_with("<br") || tag == "</p>" || tag == "</div>" {
            widest = widest.max(line);
            (line, word) = (0.0, 0.0);
        }
        at = to;
    }
    (widest.max(line), longest)
}

/// Accorde les dimensions en pixels des formules à la taille du texte du tableau.
fn shrink(html: &str, size: f64) -> String {
    static PX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#" width="(\d+)" height="(\d+)""#).unwrap());
    PX.replace_all(html, |c: &regex::Captures| {
        let px = |s: &str| (s.parse::<f64>().unwrap_or(1.0) * size).round().max(1.0);
        format!(" width=\"{}\" height=\"{}\"", px(&c[1]), px(&c[2]))
    })
    .into_owned()
}

pub fn convert(html: &str, math: &mut MathBank, table_images: bool) -> Output {
    let doc = Html::parse_document(html);
    let root = ["article.ltx_document", ".ltx_document", "article", "main", "body"]
        .iter()
        .find_map(|s| doc.select(&sel(s)).next())
        .unwrap_or_else(|| doc.root_element());
    let refs = root
        .select(&sel("a[href^='#']"))
        .filter(|a| !a.ancestors().filter_map(ElementRef::wrap).any(skipped))
        .map(|a| a.attr("href").unwrap()[1..].to_string())
        .collect();
    let title = root
        .select(&sel("h1.ltx_title_document"))
        .next()
        .or_else(|| doc.select(&sel("title")).next())
        .or_else(|| root.select(&sel("h1")).next())
        .map(text_of)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Sans titre".into());
    let mut seen = HashSet::new();
    let authors = root
        .select(&sel(".ltx_personname"))
        .flat_map(person)
        .filter(|a| seen.insert(a.clone()))
        .collect();
    let lang = doc.root_element().attr("lang").filter(|l| !l.is_empty()).unwrap_or("en").to_string();

    let mut c = Conv {
        math,
        refs,
        emitted: HashSet::new(),
        out: String::new(),
        runin: String::new(),
        notes: vec![],
        note_count: 0,
        pieces: vec![],
        figures: vec![],
        draw_tables: table_images,
        tables: vec![],
        plain_tables: 0,
        nest: 0,
        chapters_mode: root.select(&sel(".ltx_chapter")).next().is_some(),
    };
    c.pieces.push(Piece { level: 1, title: title.clone(), html: String::new(), toc: vec![] });
    c.flow(root, "");
    c.end_piece();
    let Conv { pieces, figures, tables, plain_tables, .. } = c;
    Output { chapters: assemble(pieces), title, authors, lang, figures, tables, plain_tables }
}

/// Noms d'auteurs seuls : les affiliations et appels de note n'ont rien à faire dans les métadonnées.
fn person(e: ElementRef) -> Vec<String> {
    let mut s = String::new();
    fn go(e: ElementRef, s: &mut String) {
        for c in e.children() {
            match c.value() {
                Node::Text(t) => s.push_str(t),
                Node::Element(_) => {
                    let c = ElementRef::wrap(c).unwrap();
                    match name(c) {
                        "br" => s.push('\n'),
                        "sup" | "math" | "a" => {}
                        _ if has(c, "ltx_note") || has(c, "ltx_tabular") || has(c, "ltx_font_typewriter") => s.push('\n'),
                        _ => go(c, s),
                    }
                }
                _ => {}
            }
        }
    }
    go(e, &mut s);
    let first = s.trim().lines().next().unwrap_or("");
    first
        .split([',', '&'])
        .flat_map(|p| p.split(" and "))
        .map(squash)
        .filter(|a| a.chars().filter(|c| c.is_alphabetic()).count() > 2 && !a.contains('@'))
        .collect()
}

impl Conv<'_> {
    /// Attribut `id` si l'élément est la cible d'un lien.
    fn id(&mut self, e: ElementRef) -> String {
        match e.attr("id") {
            Some(i) if self.refs.contains(i) && self.emitted.insert(i.into()) => format!(" id=\"{}\"", attr(i)),
            _ => String::new(),
        }
    }

    /// Ancres vides pour les cibles contenues dans un élément rendu d'un bloc.
    fn anchors(&mut self, e: ElementRef) -> String {
        let all: Vec<ElementRef> = e.descendants().filter_map(ElementRef::wrap).collect();
        all.into_iter()
            .map(|d| self.id(d))
            .filter(|i| !i.is_empty())
            .map(|i| format!("<span{i}></span>"))
            .collect()
    }

    fn capture(&mut self, f: impl FnOnce(&mut Self)) -> String {
        let saved = std::mem::take(&mut self.out);
        self.nest += 1;
        f(self);
        self.nest -= 1;
        std::mem::replace(&mut self.out, saved)
    }

    fn end_piece(&mut self) {
        self.flush_runin();
        for (id, body) in std::mem::take(&mut self.notes) {
            self.out.push_str(&format!("<aside epub:type=\"footnote\" id=\"{id}\">{body}</aside>\n"));
        }
        self.pieces.last_mut().unwrap().html = std::mem::take(&mut self.out);
    }

    fn flush_runin(&mut self) {
        if !self.runin.is_empty() {
            let r = std::mem::take(&mut self.runin);
            self.out.push_str(&format!("<p class=\"c\">{}</p>\n", r.trim_end()));
        }
    }

    /// Enfants d'un conteneur : les suites d'éléments en ligne sont regroupées en paragraphes.
    fn flow(&mut self, e: ElementRef, class: &str) {
        let mut run = String::new();
        let mut first = true;
        for n in e.children() {
            if is_block(n) {
                self.para(&mut run, class, &mut first);
                self.block(ElementRef::wrap(n).unwrap());
                first = false;
            } else {
                run.push_str(&self.inline(n));
            }
        }
        self.para(&mut run, class, &mut first);
    }

    fn para(&mut self, run: &mut String, class: &str, first: &mut bool) {
        let html = std::mem::take(run);
        if html.trim().is_empty() {
            return;
        }
        let lead = std::mem::take(&mut self.runin);
        // Suite d'un paragraphe interrompu par une équation : pas d'alinéa.
        let class = if !lead.is_empty() || !*first { "c" } else { class };
        *first = false;
        let class = if class.is_empty() { String::new() } else { format!(" class=\"{class}\"") };
        self.out.push_str(&format!("<p{class}>{lead}{}</p>\n", tidy(html.trim())));
    }

    fn wrapped(&mut self, e: ElementRef, class: &str) {
        let id = self.id(e);
        let body = self.capture(|c| {
            c.flow(e, "");
            c.flush_runin();
        });
        if !body.trim().is_empty() {
            self.out.push_str(&format!("<div class=\"{class}\"{id}>\n{body}</div>\n"));
        }
    }

    fn block(&mut self, e: ElementRef) {
        if skipped(e) || has(e, "ltx_authors") || has(e, "ltx_title_document") {
            return;
        }
        let tag = name(e);
        if is_equation(e) {
            return self.equation(e);
        }
        if has(e, "ltx_tabular") || tag == "table" {
            return self.table(e);
        }
        if has(e, "ltx_abstract") {
            return self.wrapped(e, "abs");
        }
        if has(e, "ltx_theorem") {
            return self.wrapped(e, "thm");
        }
        if has(e, "ltx_proof") {
            return self.wrapped(e, "prf");
        }
        if has(e, "ltx_bibitem") {
            return self.bibitem(e);
        }
        if has(e, "ltx_listing") {
            return self.listing(e);
        }
        if tag == "figcaption" || has(e, "ltx_caption") {
            let id = self.id(e);
            let t = self.children(e);
            self.out.push_str(&format!("<p class=\"cap\"{id}>{}</p>\n", tidy(t.trim())));
            return;
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.heading(e),
            "figure" => self.wrapped(e, "fig"),
            "blockquote" => self.wrapped(e, "quote"),
            "li" | "dd" => self.item(e),
            "dt" => {
                let t = self.children(e);
                self.runin.push_str(&format!("<b>{}</b> ", t.trim()));
            }
            "pre" => {
                let id = self.id(e);
                let t: String = e.text().collect();
                self.out.push_str(&format!("<pre{id}>{}</pre>\n", encode_text(&t)));
            }
            "hr" => {}
            // Suite d'une phrase interrompue par une équation : pas d'alinéa.
            "p" if e.prev_siblings().filter_map(ElementRef::wrap).next().is_some_and(is_equation) => {
                let id = self.id(e);
                if !id.is_empty() {
                    self.runin.push_str(&format!("<span{id}></span>"));
                }
                self.flow(e, "c");
            }
            _ => {
                // Conteneur neutre : on garde l'ancre et on aplatit.
                let id = self.id(e);
                if !id.is_empty() {
                    if tag == "section" {
                        // Portée par le titre qui suit.
                        self.emitted.remove(e.attr("id").unwrap());
                    } else {
                        self.runin.push_str(&format!("<span{id}></span>"));
                    }
                }
                self.flow(e, "");
            }
        }
    }

    fn heading(&mut self, e: ElementRef) {
        let own = self.id(e);
        let parent = e.parent().and_then(ElementRef::wrap).filter(|p| name(*p) == "section");
        let id = match parent {
            Some(p) => {
                let i = self.id(p);
                if i.is_empty() { own } else { i }
            }
            None => own,
        };
        let inner = tidy(self.children(e).trim());
        if inner.is_empty() {
            return;
        }
        if has(e, "ltx_runin") {
            let (o, c) = if has(e, "ltx_title_proof") { ("<i>", "</i>") } else { ("<b>", "</b>") };
            self.runin.push_str(&format!("<span{id}>{o}{inner}{c}</span> "));
            return;
        }
        let shift = u8::from(self.chapters_mode);
        let kind = e.value().classes().find_map(|c| c.strip_prefix("ltx_title_"));
        let level = match kind {
            Some("part" | "chapter") => 1,
            Some("section") => 1 + shift,
            Some("appendix" | "bibliography" | "index" | "acknowledgements") => 1,
            Some("subsection") => 2 + shift,
            Some("subsubsection") => 3 + shift,
            Some("abstract") | Some("paragraph" | "subparagraph") => 4,
            _ => name(e)[1..].parse().unwrap_or(4),
        }
        .min(4);
        if self.nest > 0 || level == 4 {
            self.flush_runin();
            self.out.push_str(&format!("<h4{id}>{inner}</h4>\n"));
            return;
        }
        let title = text_of(e);
        let raw_id = Regex::new("id=\"([^\"]*)\"").unwrap().captures(&id).map(|c| c[1].to_string());
        if level <= 2 {
            self.end_piece();
            self.pieces.push(Piece { level, title: title.clone(), html: String::new(), toc: vec![] });
        } else {
            self.flush_runin();
        }
        // La table des matières a besoin d'une cible même si aucun lien n'y mène.
        let anchor = raw_id.unwrap_or_else(|| {
            let n: usize = self.pieces.iter().map(|p| p.toc.len()).sum();
            format!("toc{n}")
        });
        self.pieces.last_mut().unwrap().toc.push((level, title, anchor.clone()));
        self.out.push_str(&format!("<h{level} id=\"{anchor}\">{inner}</h{level}>\n"));
    }

    fn item(&mut self, e: ElementRef) {
        let ordered = e.parent().and_then(ElementRef::wrap).filter(|p| name(*p) == "ol");
        let tagged = e.child_elements().any(|c| has(c, "ltx_tag"));
        let mark = match ordered {
            _ if tagged || name(e) == "dd" => String::new(),
            Some(p) => {
                let n = p.child_elements().take_while(|c| *c != e).filter(|c| name(*c) == "li").count();
                format!("{}. ", n + 1)
            }
            None => "• ".into(),
        };
        self.flush_runin_unless_dt(e);
        let id = self.id(e);
        let lead = std::mem::take(&mut self.runin);
        let body = self.capture(|c| {
            c.runin = format!("{lead}{mark}");
            let mut run = String::new();
            let mut first = true;
            for n in e.children() {
                match ElementRef::wrap(n) {
                    Some(t) if has(t, "ltx_tag") => {
                        let s = c.children(t);
                        c.runin.push_str(&format!("{} ", s.trim()));
                    }
                    Some(b) if is_block(n) => {
                        c.para(&mut run, "", &mut first);
                        c.block(b);
                        first = false;
                    }
                    _ => run.push_str(&c.inline(n)),
                }
            }
            c.para(&mut run, "", &mut first);
            c.flush_runin();
        });
        self.out.push_str(&format!("<div class=\"item\"{id}>{body}</div>\n"));
    }

    fn flush_runin_unless_dt(&mut self, e: ElementRef) {
        if name(e) != "dd" {
            self.flush_runin();
        }
    }

    fn bibitem(&mut self, e: ElementRef) {
        let id = self.id(e);
        let mut parts = Vec::new();
        for c in e.children() {
            let Some(el) = ElementRef::wrap(c) else { continue };
            if skipped(el) {
                continue;
            }
            let t = self.children(el);
            let t = squash(&t);
            if t.is_empty() {
                continue;
            }
            parts.push(if has(el, "ltx_tag") { format!("<b>{t}</b>") } else { t });
        }
        self.out.push_str(&format!("<p class=\"bib\"{id}>{}</p>\n", parts.join(" ")));
    }

    fn listing(&mut self, e: ElementRef) {
        self.flush_runin();
        let id = self.id(e);
        let code = has(e, "ltx_lstlisting");
        let lines: Vec<ElementRef> = e.select(&sel(".ltx_listingline")).collect();
        if lines.is_empty() {
            return self.wrapped(e, "code");
        }
        let mut body = String::new();
        for l in lines {
            let lid = self.id(l);
            let t = self.children(l);
            let t = if code { t.trim_end().trim_start_matches('\n').to_string() } else { tidy(t.trim()) };
            body.push_str(&format!("<p class=\"ln\"{lid}>{}</p>\n", if t.is_empty() { "\u{a0}" } else { &t }));
        }
        let class = if code { "code mono" } else { "code" };
        self.out.push_str(&format!("<div class=\"{class}\"{id}>\n{body}</div>\n"));
    }

    fn equation(&mut self, e: ElementRef) {
        self.flush_runin();
        let anchors = self.anchors(e);
        // Lignes en attente : cellules LaTeX, MathML d'origine et numéro.
        let mut rows: Vec<(Vec<String>, Vec<ElementRef>, String)> = vec![];
        let math_sel = sel("math");
        let mut html = String::new();
        let trs: Vec<ElementRef> = e
            .select(&sel("tr, .ltx_eqn_row"))
            .filter(|r| r.ancestors().filter_map(ElementRef::wrap).find(|a| is_equation(*a)).is_some_and(|a| a == e))
            .collect();
        let trs = if trs.is_empty() { vec![e] } else { trs };
        for tr in trs {
            let number = tr
                .select(&sel(".ltx_tag_equation, .ltx_tag_equationgroup"))
                .next()
                .map(|t| self.children(t).trim().to_string())
                .unwrap_or_default();
            let mut cells = vec![];
            let mut maths = vec![];
            for td in tr.child_elements().filter(|c| !skipped(*c)) {
                let ms: Vec<ElementRef> = if name(td) == "math" { vec![td] } else { td.select(&math_sel).collect() };
                if has(td, "ltx_eqn_eqno") && ms.is_empty() {
                    continue;
                }
                let tex: Vec<String> = ms.iter().map(|m| math::source(*m)).collect();
                maths.extend(ms);
                cells.push(tex.join(" "));
            }
            if maths.is_empty() {
                // \intertext, ou contenu non mathématique dans une équation.
                let t: String = tr.child_elements().filter(|c| !has(*c, "ltx_eqn_eqno")).map(|c| self.children(c)).collect();
                if !t.trim().is_empty() {
                    html.push_str(&self.equation_rows(std::mem::take(&mut rows)));
                    html.push_str(&format!("<p class=\"c\">{}</p>\n", tidy(t.trim())));
                }
                continue;
            }
            let numbered = !number.is_empty();
            rows.push((cells, maths, number));
            // Plusieurs numéros : une équation par numéro.
            if numbered {
                html.push_str(&self.equation_rows(std::mem::take(&mut rows)));
            }
        }
        html.push_str(&self.equation_rows(rows));
        match html.strip_prefix("<div class=\"eq") {
            Some(rest) => {
                let (head, tail) = rest.split_once('>').unwrap();
                self.out.push_str(&format!("<div class=\"eq{head}>{anchors}{tail}"));
            }
            None => self.out.push_str(&html),
        }
    }

    fn equation_rows(&mut self, rows: Vec<(Vec<String>, Vec<ElementRef>, String)>) -> String {
        if rows.is_empty() {
            return String::new();
        }
        let number: String = rows.iter().map(|r| r.2.as_str()).collect();
        let no = if number.is_empty() { String::new() } else { format!("<span class=\"eqno\">{number}</span>") };
        let lines: Vec<(String, bool)> = if self.math.mode == MathMode::Mathml {
            rows.iter().map(|r| (r.1.iter().map(|m| math::mathml_display(*m)).collect::<Vec<_>>().join(" "), false)).collect()
        } else {
            let fallback: String = rows.iter().flat_map(|r| &r.1).map(|m| math::plain(*m)).collect::<Vec<_>>().join(" ");
            let tex: Vec<Vec<String>> = rows.into_iter().map(|r| r.0).collect();
            self.math.display(&tex, &fallback)
        };
        if let [(one, _)] = lines.as_slice() {
            return format!("<div class=\"eq\">{no}{one}</div>\n");
        }
        let body: String = lines
            .iter()
            .map(|(h, cont)| format!("<div class=\"{}\">{h}</div>\n", if *cont { "l k" } else { "l" }))
            .collect();
        format!("<div class=\"eq multi\">{no}\n{body}</div>\n")
    }

    fn table(&mut self, e: ElementRef) {
        self.flush_runin();
        let id = self.id(e);
        let own = |r: &ElementRef| {
            r.ancestors().filter_map(ElementRef::wrap).find(|a| has(*a, "ltx_tabular") || name(*a) == "table").is_some_and(|a| a == e)
        };
        let trs: Vec<ElementRef> = e.select(&sel("tr, .ltx_tr")).filter(own).collect();
        // Un tableau dans une cellule est dessiné avec celui qui le contient.
        let draw = std::mem::take(&mut self.draw_tables);
        let mut rows: Vec<Vec<Cell>> = vec![];
        for tr in trs {
            let mut row = vec![];
            for td in tr.child_elements().filter(|c| matches!(name(*c), "td" | "th") || has(*c, "ltx_td")) {
                let span = |k: &str| -> usize {
                    td.attr(k)
                        .or_else(|| td.value().classes().find_map(|c| c.strip_prefix(&format!("ltx_{k}_"))))
                        .and_then(|v| v.parse().ok())
                        .filter(|v| (1..=100).contains(v))
                        .unwrap_or(1)
                };
                let (cs, rs) = (span("colspan"), span("rowspan"));
                let mut class = vec![];
                for (c, short) in [("ltx_align_center", "ac"), ("ltx_align_right", "ar"), ("ltx_border_t", "bt"), ("ltx_border_tt", "bt"), ("ltx_border_b", "bb"), ("ltx_border_bb", "bb")] {
                    if has(td, c) && !class.contains(&short) {
                        class.push(short);
                    }
                }
                let inner = if td.children().any(is_block) {
                    let b = self.capture(|c| {
                        c.flow(td, "c");
                        c.flush_runin();
                    });
                    format!("<div class=\"cell\">{b}</div>")
                } else {
                    tidy(self.children(td).trim())
                };
                let tag = if name(td) == "th" { "th" } else { "td" };
                row.push(Cell { tag, class, span: (cs, rs), width: extent(&inner), inner });
            }
            if !row.is_empty() {
                rows.push(row);
            }
        }
        self.draw_tables = draw;
        if rows.is_empty() {
            return;
        }
        // Une cellule courte avec des chiffres ou une formule ne se coupe pas ; une phrase, si.
        let solid = |c: &Cell| c.width.0 <= 11.0 && (c.inner.contains("<img") || c.inner.contains(|x: char| x.is_ascii_digit()));
        if draw {
            let cells: Vec<Vec<table::Cell>> = rows
                .iter()
                .map(|r| r.iter().map(|c| c.to_draw(solid(c))).collect())
                .collect();
            match table::draw(&cells, self.math, self.math.line_em) {
                Ok(Some(pictures)) => return self.push_pictures(&id, &cells, pictures),
                Ok(None) => {}
                Err(e) => eprintln!("Tableau non dessiné : {e:#}"),
            }
            self.plain_tables += 1;
        }
        let mut columns: Vec<f64> = vec![];
        for row in &rows {
            let mut k = 0;
            for c in row {
                columns.resize(columns.len().max(k + c.span.0), 0.0);
                if c.span.0 == 1 {
                    let need = if solid(c) { c.width.0 } else { c.width.0.min(c.width.1.max(7.0)) };
                    columns[k] = columns[k].max(need);
                }
                k += c.span.0;
            }
        }
        let total: f64 = columns.iter().map(|w| w + 0.7).sum();
        let fit = self.math.line_em / total;
        // Des classes plutôt qu'un style : plus de lecteurs les respectent.
        let (class, size) = [("t85", 0.85), ("t75", 0.75), ("t65", 0.65), ("t55", 0.55)].into_iter().find(|t| t.1 <= fit).unwrap_or(("t50", 0.5));
        let fits = size <= fit;
        let mut body = String::new();
        for row in rows {
            body.push_str("<tr>");
            for mut c in row {
                if fits && c.span.0 == 1 && solid(&c) {
                    c.class.push("nb");
                }
                body.push_str(&format!("<{}", c.tag));
                if !c.class.is_empty() {
                    body.push_str(&format!(" class=\"{}\"", c.class.join(" ")));
                }
                if c.span.0 > 1 {
                    body.push_str(&format!(" colspan=\"{}\"", c.span.0));
                }
                if c.span.1 > 1 {
                    body.push_str(&format!(" rowspan=\"{}\"", c.span.1));
                }
                body.push_str(&format!(">{}</{}>", shrink(&c.inner, size), c.tag));
            }
            body.push_str("</tr>\n");
        }
        self.out.push_str(&format!("<table class=\"{class}\"{id}>\n{body}</table>\n"));
    }

    fn push_pictures(&mut self, id: &str, cells: &[Vec<table::Cell>], pictures: Vec<table::Picture>) {
        static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#" id="[^"]*""#).unwrap());
        // Les liens vers l'intérieur du tableau mènent désormais à l'image.
        let anchors: String =
            cells.iter().flatten().flat_map(|c| ID.find_iter(&c.html)).map(|i| format!("<span{}></span>", i.as_str())).collect();
        let text: Vec<String> = cells
            .iter()
            .map(|r| r.iter().map(|c| text_of(Html::parse_fragment(&c.html).root_element())).collect::<Vec<_>>().join(" | "))
            .collect();
        let text: String = text.join(" ; ").chars().take(1000).collect();
        let count = pictures.len();
        for (k, p) in pictures.into_iter().enumerate() {
            let name = format!("img/t{}.png", self.tables.len());
            let px = |em: f64| (em * math::CSS_PX_PER_EM).round().max(1.0);
            let alt = if k == 0 { text.clone() } else { format!("{}/{count}", k + 1) };
            let (id, anchors) = if k == 0 { (id, anchors.as_str()) } else { ("", "") };
            self.out.push_str(&format!(
                "<div class=\"img tab\"{id}>{anchors}<img src=\"{name}\" alt=\"{}\" width=\"{}\" height=\"{}\" style=\"width:{:.3}em;height:auto\"/></div>\n",
                attr(&alt), px(p.width), px(p.height), p.width
            ));
            self.tables.push((name, p.png));
        }
    }

    fn children(&mut self, e: ElementRef) -> String {
        e.children().map(|c| self.inline(c)).collect()
    }

    fn inline(&mut self, n: NodeRef<Node>) -> String {
        let e = match n.value() {
            Node::Text(t) => return encode_text(&**t).into_owned(),
            Node::Element(_) => ElementRef::wrap(n).unwrap(),
            _ => return String::new(),
        };
        if skipped(e) {
            return String::new();
        }
        match name(e) {
            "math" => return self.math.inline(e),
            "br" => return "<br/>".into(),
            "img" | "object" | "embed" => return self.image(e),
            "svg" => return self.picture(e),
            "a" => return self.link(e),
            _ => {}
        }
        if has(e, "ltx_note") {
            return self.note(e);
        }
        if has(e, "ltx_ERROR") {
            return String::new();
        }
        let id = self.id(e);
        let inner = self.children(e);
        let tag = match name(e) {
            t @ ("sub" | "sup" | "b" | "i" | "code") => t,
            "strong" => "b",
            "em" => "i",
            "tt" | "kbd" | "samp" => "code",
            _ if has(e, "ltx_font_bold") => "b",
            _ if has(e, "ltx_font_italic") || has(e, "ltx_font_slanted") => "i",
            _ if has(e, "ltx_font_typewriter") => "code",
            _ if has(e, "ltx_font_smallcaps") => "sc",
            // Un bloc rencontré en contexte en ligne : au moins une séparation.
            "p" | "div" | "li" | "tr" => return format!("<span{id}>{inner}</span> "),
            _ if id.is_empty() => return inner,
            _ => "span",
        };
        if inner.trim().is_empty() && id.is_empty() {
            return inner;
        }
        match tag {
            "sc" => format!("<span class=\"sc\"{id}>{inner}</span>"),
            t => format!("<{t}{id}>{inner}</{t}>"),
        }
    }

    fn link(&mut self, e: ElementRef) -> String {
        let id = self.id(e);
        let inner = self.children(e);
        let href = e.attr("href").unwrap_or("").trim();
        let ok = href.starts_with("http://") || href.starts_with("https://") || (href.starts_with("mailto:") && href.len() > 7) || (href.starts_with('#') && href.len() > 1);
        if !ok || inner.trim().is_empty() {
            return if id.is_empty() { inner } else { format!("<span{id}>{inner}</span>") };
        }
        format!("<a{id} href=\"{}\">{inner}</a>", attr(href))
    }

    fn note(&mut self, e: ElementRef) -> String {
        let id = self.id(e);
        let Some(content) = e.select(&sel(".ltx_note_content")).next() else {
            return self.children(e);
        };
        self.note_count += 1;
        let n = self.note_count;
        // Le marqueur est répété dans le contenu : on le retire.
        let body: String = content
            .children()
            .filter(|c| ElementRef::wrap(*c).is_none_or(|c| !has(c, "ltx_note_mark") && !has(c, "ltx_tag_note") && !has(c, "ltx_note_type")))
            .map(|c| self.inline(c))
            .collect();
        let body = format!("<p class=\"c\"><a href=\"#nr{n}\">{n}.</a> {}</p>", tidy(body.trim()));
        self.notes.push((format!("fn{n}"), body));
        let anchor = if id.is_empty() { String::new() } else { format!("<span{id}></span>") };
        format!("{anchor}<sup><a epub:type=\"noteref\" id=\"nr{n}\" href=\"#fn{n}\">{n}</a></sup>")
    }

    fn add_figure(&mut self, origin: Origin) -> String {
        if let Origin::Link(l) = &origin
            && let Some(f) = self.figures.iter().find(|f| matches!(&f.origin, Origin::Link(k) if k == l)) {
                return f.stem.clone();
            }
        let stem = format!("img/f{}", self.figures.len());
        self.figures.push(Figure { origin, stem: stem.clone() });
        stem
    }

    fn image(&mut self, e: ElementRef) -> String {
        let Some(src) = e.attr("src").or_else(|| e.attr("data")).filter(|s| !s.is_empty()) else {
            return String::new();
        };
        let id = self.id(e);
        let stem = self.add_figure(Origin::Link(src.to_string()));
        let px = |k: &str| e.attr(k).and_then(|v| v.trim_end_matches("px").parse::<f64>().ok());
        let alt = e.attr("alt").filter(|a| !a.contains("Refer to caption")).unwrap_or("Figure");
        figure_tag(&stem, alt, &id, px("width"))
    }

    /// Schéma TikZ : SVG dont les étiquettes HTML (`foreignObject`) sont remplacées par du SVG pur.
    fn picture(&mut self, e: ElementRef) -> String {
        let id = self.id(e);
        let mut svg = String::new();
        svg_node(e, true, &mut svg);
        let w = e.attr("width").and_then(|w| w.trim_end_matches("px").trim_end_matches("pt").parse().ok());
        let stem = self.add_figure(Origin::Inline(svg));
        figure_tag(&stem, "Figure", &id, w)
    }
}

/// L'extension `@` est résolue une fois la figure chargée.
fn figure_tag(stem: &str, alt: &str, id: &str, width: Option<f64>) -> String {
    match width {
        // Pictogramme dans le texte.
        Some(w) if w < 40.0 => format!("<img{id} src=\"{stem}@\" alt=\"{}\" style=\"width:{:.2}em\"/>", attr(alt), w / 14.0),
        w => {
            let pct = w.map_or(100.0, |w| (w / 300.0 * 100.0).clamp(30.0, 100.0));
            format!("<img{id} class=\"f\" src=\"{stem}@\" alt=\"{}\" style=\"width:{pct:.0}%\"/>", attr(alt))
        }
    }
}

fn svg_node(e: ElementRef, root: bool, out: &mut String) {
    let tag = name(e);
    if tag.eq_ignore_ascii_case("foreignObject") {
        return foreign_object(e, out);
    }
    out.push_str(&format!("<{tag}"));
    if root {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
    }
    for (k, v) in e.value().attrs() {
        if !k.starts_with("xmlns") && !k.contains(':') && k != "class" {
            out.push_str(&format!(" {k}=\"{}\"", attr(v)));
        }
    }
    out.push('>');
    for c in e.children() {
        match c.value() {
            Node::Text(t) => out.push_str(&encode_text(&**t)),
            Node::Element(_) => svg_node(ElementRef::wrap(c).unwrap(), false, out),
            _ => {}
        }
    }
    out.push_str(&format!("</{tag}>"));
}

fn foreign_object(e: ElementRef, out: &mut String) {
    const EM: f64 = 13.8;
    let num = |k: &str| e.attr(k).and_then(|v| v.trim_end_matches("pt").parse::<f64>().ok()).unwrap_or(0.0);
    let (w, h) = (num("width"), num("height"));
    let maths: Vec<ElementRef> = e.select(&sel("math")).collect();
    let text = text_of(e);
    let transform = e.attr("transform").map(|t| format!(" transform=\"{}\"", attr(t))).unwrap_or_default();
    out.push_str(&format!("<g{transform}>"));
    let only_math = maths.len() == 1 && text == squash(&math::plain(maths[0]));
    match only_math.then(|| math::standalone_svg(maths[0])).flatten() {
        Some((svg, mw, mh)) => {
            // Dimensions explicites sur le <svg> imbriqué ; le viewBox est déjà présent.
            let inner = &svg[svg.find("<svg").unwrap_or(0)..];
            let open = inner.find('>').unwrap_or(0);
            let vb = Regex::new("viewBox=\"[^\"]*\"").unwrap().find(&inner[..open]).map_or("", |m| m.as_str());
            let y = (h - mh * EM) / 2.0;
            out.push_str(&format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" x=\"0\" y=\"{y:.2}\" width=\"{:.2}\" height=\"{:.2}\" {vb}>{}",
                mw * EM,
                mh * EM,
                &inner[open + 1..]
            ));
        }
        None => {
            let lines = textwrap::wrap(&text, ((w / (EM * 0.48)).ceil() as usize + 2).max(4));
            for (i, l) in lines.iter().enumerate() {
                out.push_str(&format!("<text x=\"0\" y=\"{:.2}\" font-size=\"{EM}\" font-family=\"serif\">{}</text>", (i as f64 + 0.85) * EM, encode_text(l)));
            }
        }
    }
    out.push_str("</g>");
}

/// Resserre les espaces et empêche la ponctuation d'être séparée de la formule qui précède.
fn tidy(s: &str) -> String {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\r\n]+").unwrap());
    static PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([(\[]?)(<img class="im"[^>]*/>)([,.;:!?)\]’”%-]*)"#).unwrap());
    let s = SPACES.replace_all(s, " ");
    PUNCT
        .replace_all(&s, |c: &Captures| {
            if c[1].is_empty() && c[3].is_empty() { c[2].to_string() } else { format!("<span class=\"nb\">{}{}{}</span>", &c[1], &c[2], &c[3]) }
        })
        .into_owned()
}

/// Répartit les morceaux en fichiers, puis résout les liens internes.
fn assemble(pieces: Vec<Piece>) -> Vec<Chapter> {
    let mut groups: Vec<Vec<Piece>> = vec![];
    for (i, p) in pieces.into_iter().enumerate() {
        let new = i <= 1
            || p.level == 1
            || groups.last().is_none_or(|g| g.iter().map(|q| q.html.len()).sum::<usize>() + p.html.len() > MAX_FILE);
        if new {
            groups.push(vec![p]);
        } else {
            groups.last_mut().unwrap().push(p);
        }
    }
    let id_re = Regex::new(" id=\"([^\"]+)\"").unwrap();
    let mut home: HashMap<String, usize> = HashMap::new();
    for (i, g) in groups.iter().enumerate() {
        for p in g {
            for c in id_re.captures_iter(&p.html) {
                home.insert(c[1].to_string(), i);
            }
        }
    }
    let file = |i: usize| format!("c{i:02}.xhtml");
    let link = Regex::new("(?s)<a([^>]*) href=\"#([^\"]+)\">(.*?)</a>").unwrap();
    groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| {
            let (level, title) = (g[0].level, g[0].title.clone());
            let mut toc = vec![];
            let mut body = String::new();
            for p in g {
                body.push_str(&p.html);
                toc.extend(p.toc.into_iter().map(|(level, title, a)| TocEntry { level, title, href: format!("{}#{a}", file(i)) }));
            }
            // La première entrée est le chapitre lui-même.
            if i > 0 && !toc.is_empty() {
                toc.remove(0);
            }
            let body = link
                .replace_all(&body, |c: &Captures| match home.get(&c[2]) {
                    Some(&h) if h == i => c[0].to_string(),
                    Some(&h) => format!("<a{} href=\"{}#{}\">{}</a>", &c[1], file(h), &c[2], &c[3]),
                    None => c[3].to_string(),
                })
                .into_owned();
            Chapter { file: file(i), title, level, body, toc }
        })
        .filter(|c| c.file == "c00.xhtml" || !c.body.trim().is_empty())
        .collect()
}
