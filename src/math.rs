//! Rendu des formules : texte HTML pour les plus simples, image sinon.

use crate::host;
use crate::tex;
use html_escape::{encode_double_quoted_attribute as attr, encode_text};
use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_types::{DisplayList, MathStyle};
use rayon::prelude::*;
use scraper::{ElementRef, Node};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum MathMode {
    /// Images PNG : fonctionne partout.
    Png,
    /// Images SVG : plus net, pour les liseuses récentes.
    Svg,
    /// MathML natif : Apple Books, Thorium, KOReader...
    Mathml,
}

/// Les polices KaTeX paraissent petites à côté des polices de liseuse.
const SCALE: f64 = 1.1;
const PAD: f64 = 0.06;
/// Proche du texte d'une liseuse à 300 points par pouce : net, et à peu près à la bonne taille si le style est ignoré.
const PNG_PX_PER_EM: f64 = 40.0;
/// Taille de texte usuelle, pour les lecteurs qui ignorent les dimensions en em.
pub const CSS_PX_PER_EM: f64 = 16.0;

struct Formula {
    name: String,
    list: DisplayList,
}

pub struct MathBank {
    pub mode: MathMode,
    /// Largeur d'écran visée, en em de texte.
    pub line_em: f64,
    index: HashMap<(String, bool), usize>,
    formulas: Vec<Formula>,
    pub text_count: usize,
    pub failures: Vec<String>,
}

fn lay(tex: &str, display: bool) -> Option<DisplayList> {
    let ast = ratex_parser::parse(tex).ok()?;
    let style = if display { MathStyle::Display } else { MathStyle::Text };
    let list = to_display_list(&layout(&ast, &LayoutOptions::default().with_style(style)));
    (list.width.is_finite() && list.width > 0.0).then_some(list)
}

fn width(tex: &str, display: bool) -> Option<f64> {
    lay(tex, display).map(|l| l.width * SCALE)
}

impl MathBank {
    pub fn new(mode: MathMode, line_em: f64) -> Self {
        Self { mode, line_em, index: HashMap::new(), formulas: vec![], text_count: 0, failures: vec![] }
    }

    fn img(&mut self, tex: &str, display: bool) -> Option<String> {
        let key = (tex.to_string(), display);
        let i = match self.index.get(&key) {
            Some(&i) => i,
            None => {
                let list = lay(tex, display)?;
                let i = self.formulas.len();
                let ext = if self.mode == MathMode::Svg { "svg" } else { "png" };
                self.formulas.push(Formula { name: format!("math/m{i}.{ext}"), list });
                self.index.insert(key, i);
                i
            }
        };
        let f = &self.formulas[i];
        let w = (f.list.width + 2.0 * PAD) * SCALE;
        let h = (f.list.height + f.list.depth + 2.0 * PAD) * SCALE;
        // Sans ces attributs, un lecteur qui ignore le style montre l'image à sa taille brute, quatre fois trop grande.
        let px = |em: f64| (em * CSS_PX_PER_EM).round().max(1.0);
        let (pw, ph) = (px(w), px(h));
        let (class, valign) = if display {
            ("dm", String::new())
        } else {
            ("im", format!(";vertical-align:{:.3}em", -(f.list.depth + PAD) * SCALE))
        };
        Some(format!(
            r#"<img class="{class}" src="{}" alt="{}" width="{pw}" height="{ph}" style="width:{w:.3}em;height:auto{valign}"/>"#,
            f.name,
            attr(tex)
        ))
    }

    fn fail(&mut self, tex: &str, fallback: &str) -> String {
        self.failures.push(tex.to_string());
        format!("<code>{}</code>", encode_text(if fallback.is_empty() { tex } else { fallback }))
    }

    /// Formule au fil du texte, à partir d'un élément `<math>`.
    pub fn inline(&mut self, math: ElementRef) -> String {
        if self.mode == MathMode::Mathml {
            return mathml(math);
        }
        if let Some(t) = as_text(math) {
            self.text_count += 1;
            return t;
        }
        let raw = source(math);
        let display = raw.trim_start().starts_with("\\displaystyle");
        let tex = tex::normalize(&raw);
        // Une longue formule est coupée pour que le paragraphe puisse passer à la ligne.
        let max = self.line_em * 0.4;
        let parts = tex::split(&tex, max, self.line_em, true, |s| width(s, display));
        let imgs: Option<Vec<String>> = parts.iter().map(|p| self.img(p, false)).collect();
        match imgs.or_else(|| Some(vec![self.img(&tex, false)?])) {
            // Marge fixe plutôt qu'une espace, que la justification étirerait.
            Some(v) => v.join("").replacen("em\"/><img", "em;margin-right:0.28em\"/><img", parts.len()),
            None => self.fail(&tex, &plain(math)),
        }
    }

    /// Lignes d'une équation hors-texte. Chaque rangée contient ses cellules LaTeX.
    /// Renvoie une liste de lignes `(html, est_une_continuation)`.
    pub fn display(&mut self, rows: &[Vec<String>], fallback: &str) -> Vec<(String, bool)> {
        let max = self.line_em * 1.12; // légère réduction tolérée avant de couper
        let rows: Vec<Vec<String>> =
            rows.iter().map(|r| r.iter().map(|c| tex::normalize(c)).collect()).collect();
        if rows.len() > 1 {
            let body: Vec<String> = rows.iter().map(|r| r.join(" & ")).collect();
            let all = format!("\\begin{{aligned}}{}\\end{{aligned}}", body.join(" \\\\ "));
            if width(&all, true).is_some_and(|w| w <= max)
                && let Some(i) = self.img(&all, true) {
                    return vec![(i, false)];
                }
        }
        let mut out = Vec::new();
        for (n, r) in rows.iter().enumerate() {
            let cont = n > 0 && r.len() > 1 && r[0].is_empty();
            let line = r.join(" ").trim().to_string();
            if line.is_empty() {
                continue;
            }
            let w = |s: &str| width(s, true);
            let widest = |v: &[String]| v.iter().filter_map(|p| w(p)).fold(0.0, f64::max);
            let mut parts = tex::split(&line, max, max, false, w);
            if widest(&parts) > max * 1.15 {
                // Une grande parenthèse extensible bloque la coupure : on fige sa taille.
                let alt = tex::split(&tex::unfence(&line), max, max, false, w);
                if alt.iter().all(|p| w(p).is_some()) && widest(&alt) < widest(&parts) {
                    parts = alt;
                }
            }
            for (k, p) in parts.iter().enumerate() {
                let html = match self.img(p, true) {
                    Some(h) => h,
                    None => self.fail(p, if rows.len() == 1 && k == 0 { fallback } else { "" }),
                };
                out.push((html, cont || k > 0));
            }
        }
        out
    }

    /// Dessine toutes les formules enregistrées, en parallèle.
    /// Largeur, hauteur totale et profondeur d'une formule, en em.
    pub fn size(&self, i: usize) -> Option<(f64, f64, f64)> {
        let l = &self.formulas.get(i)?.list;
        Some(((l.width + 2.0 * PAD) * SCALE, (l.height + l.depth + 2.0 * PAD) * SCALE, (l.depth + PAD) * SCALE))
    }

    /// Image d'une formule à `px` pixels par em de texte, et sa profondeur en pixels.
    pub fn raster(&self, i: usize, px: f64) -> Result<(image::GrayImage, f64), String> {
        let l = &self.formulas[i].list;
        Ok((bitmap(l, px * SCALE)?, (l.depth + PAD) * SCALE * px))
    }

    /// Dessine les formules dont le livre se sert ; les autres n'étaient que dans des tableaux en images.
    pub fn render(&self, used: impl Fn(&str) -> bool) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
        let formulas: Vec<&Formula> = self.formulas.iter().filter(|f| used(&f.name)).collect();
        let progress = host::Progress::new("Équations", formulas.len());
        formulas
            .par_iter()
            .map(|f| {
                let data = if self.mode == MathMode::Svg {
                    svg(&f.list, 40.0).into_bytes()
                } else {
                    png(&f.list).map_err(|e| anyhow::anyhow!("rendu de {} : {e}", f.name))?
                };
                progress.tick();
                Ok((f.name.clone(), data))
            })
            .collect()
    }
}

fn svg(list: &DisplayList, em: f64) -> String {
    let opts = ratex_svg::SvgOptions {
        font_size: em,
        padding: PAD * em,
        stroke_width: em * 0.04,
        embed_glyphs: true,
        font_dir: String::new(),
    };
    ratex_svg::render_to_svg_with_color_syntax(list, &opts, ratex_svg::SvgColorSyntax::Rgb)
}

/// SVG autonome d'une formule, avec ses dimensions en em (pour les schémas TikZ).
pub fn standalone_svg(math: ElementRef) -> Option<(String, f64, f64)> {
    let list = lay(&tex::normalize(&source(math)), false)?;
    let (w, h) = (list.width + 2.0 * PAD, list.height + list.depth + 2.0 * PAD);
    Some((svg(&list, 40.0), w, h))
}

/// En 16 niveaux de gris : c'est ce qu'affiche une dalle e-ink, et c'est très compact.
fn png(list: &DisplayList) -> Result<Vec<u8>, String> {
    gray4(&bitmap(list, PNG_PX_PER_EM)?)
}

fn bitmap(list: &DisplayList, em: f64) -> Result<image::GrayImage, String> {
    let opts = ratex_render::RenderOptions {
        font_size: em as f32,
        padding: (PAD * em) as f32,
        ..Default::default()
    };
    let raw = ratex_render::render_to_png(list, &opts)?;
    Ok(image::load_from_memory(&raw).map_err(|e| e.to_string())?.to_luma8())
}

/// PNG en 16 niveaux de gris.
pub fn gray4(img: &image::GrayImage) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let mut packed = Vec::with_capacity((w as usize / 2 + 1) * h as usize);
    for row in img.as_raw().chunks(w as usize) {
        for px in row.chunks(2) {
            let q = |v: u8| ((v as u16 * 15 + 127) / 255) as u8;
            packed.push(q(px[0]) << 4 | px.get(1).map_or(0, |&v| q(v)));
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Four);
    enc.set_compression(png::Compression::High);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&packed).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Source LaTeX d'un élément `<math>` (attribut `alttext` ou annotation).
pub fn source(math: ElementRef) -> String {
    if let Some(a) = math.attr("alttext") {
        return a.to_string();
    }
    math.descendants()
        .filter_map(ElementRef::wrap)
        .find(|e| e.attr("encoding") == Some("application/x-tex"))
        .map(|e| e.text().collect())
        .unwrap_or_default()
}

/// Contenu textuel brut du MathML, sans les annotations.
pub fn plain(e: ElementRef) -> String {
    let mut s = String::new();
    for c in e.children() {
        match c.value() {
            Node::Text(t) => s.push_str(t.trim()),
            Node::Element(el) if !el.name().starts_with("annotation") => {
                s.push_str(&plain(ElementRef::wrap(c).unwrap()))
            }
            _ => {}
        }
    }
    s.retain(|c| !is_invisible(c));
    s
}

fn mathml(math: ElementRef) -> String {
    fn go(e: ElementRef, out: &mut String) {
        let name = e.value().name();
        if name.starts_with("annotation") {
            return;
        }
        if name == "semantics" {
            e.child_elements().for_each(|c| go(c, out));
            return;
        }
        out.push_str(&format!("<{name}"));
        if name == "math" {
            out.push_str(r#" xmlns="http://www.w3.org/1998/Math/MathML""#);
        }
        for (k, v) in e.value().attrs() {
            if !["id", "class", "xref", "intent", "xmlns", "style"].contains(&k) {
                out.push_str(&format!(" {k}=\"{}\"", attr(v)));
            }
        }
        out.push('>');
        for c in e.children() {
            match c.value() {
                Node::Text(t) => out.push_str(&encode_text(&**t)),
                Node::Element(_) => go(ElementRef::wrap(c).unwrap(), out),
                _ => {}
            }
        }
        out.push_str(&format!("</{name}>"));
    }
    let mut out = String::new();
    go(math, &mut out);
    out
}

pub fn mathml_display(math: ElementRef) -> String {
    mathml(math)
}

fn is_invisible(c: char) -> bool {
    matches!(c, '\u{2061}'..='\u{2064}' | '\u{200b}')
}

/// Caractères présents dans pratiquement toutes les polices de liseuse (proche de WGL4).
/// Le reste passe en image, pour ne jamais afficher un carré vide au milieu d'une formule.
fn is_safe(c: char) -> bool {
    matches!(c,
        ' '..='~' | '\u{a0}'..='\u{ff}'
        | 'Α'..='Ω' | 'α'..='ω'
        | '−' | '≤' | '≥' | '≠' | '≈' | '∞' | '′' | '…' | '∂' | '∑' | '∏' | '√' | '–' | '—'
        | '←' | '↑' | '→' | '↓' | '↔' | '∩' | '≡' | '∫')
}

/// Équivalents courants de symboles que beaucoup de polices n'ont pas.
fn common(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    for c in t.chars().filter(|c| !is_invisible(*c)) {
        match c {
            '⋅' | '∙' => s.push('·'),
            '∗' => s.push('*'),
            '∼' => s.push('~'),
            '∣' => s.push('|'),
            '‖' | '∥' => s.push_str("||"),
            '\u{2002}'..='\u{200a}' | '\u{202f}' | '\u{205f}' => s.push(' '),
            _ => s.push(c),
        }
    }
    s
}

#[derive(Clone, Copy, PartialEq)]
struct Face {
    bold: bool,
    italic: bool,
    /// Balises de la famille : aucune, sans empattement ou chasse fixe.
    family: Option<(&'static str, &'static str)>,
}

/// Lettre ordinaire et style d'un caractère mathématique Unicode (`𝐁`, `𝑪`, `𝖧`, `𝙱`, `𝝁`).
/// Les lettres calligraphiques, gothiques ou ajourées n'ont pas d'équivalent.
fn plain_letter(c: char) -> Option<(char, Face)> {
    const SANS: Option<(&str, &str)> = Some(("<span class=\"sf\">", "</span>"));
    const MONO: Option<(&str, &str)> = Some(("<code>", "</code>"));
    let n = c as u32;
    let face = |bold, italic, family| Face { bold, italic, family };
    if (0x1D400..0x1D6A4).contains(&n) {
        let (alphabet, k) = ((n - 0x1D400) / 52, (n - 0x1D400) % 52);
        let f = match alphabet {
            0 => face(true, false, None),
            1 => face(false, true, None),
            2 => face(true, true, None),
            8 => face(false, false, SANS),
            9 => face(true, false, SANS),
            10 => face(false, true, SANS),
            11 => face(true, true, SANS),
            12 => face(false, false, MONO),
            _ => return None,
        };
        let base = if k < 26 { b'A' + k as u8 } else { b'a' + (k - 26) as u8 };
        return Some((base as char, f));
    }
    if (0x1D6A8..0x1D7CA).contains(&n) {
        let (alphabet, k) = ((n - 0x1D6A8) / 58, (n - 0x1D6A8) % 58);
        let base = match k {
            0..=16 | 18..=24 => 0x391 + k,
            26..=50 => 0x3B1 + k - 26,
            _ => return None,
        };
        let f = match alphabet {
            0 => face(true, false, None),
            1 => face(false, true, None),
            2 => face(true, true, None),
            3 => face(true, false, SANS),
            _ => face(true, true, SANS),
        };
        return Some((char::from_u32(base)?, f));
    }
    if (0x1D7CE..=0x1D7FF).contains(&n) {
        let (alphabet, k) = ((n - 0x1D7CE) / 10, (n - 0x1D7CE) % 10);
        let f = match alphabet {
            0 => face(true, false, None),
            2 => face(false, false, SANS),
            3 => face(true, false, SANS),
            4 => face(false, false, MONO),
            _ => return None,
        };
        return Some(((b'0' + k as u8) as char, f));
    }
    None
}

fn as_text(math: ElementRef) -> Option<String> {
    let mut out = String::new();
    text_children(math, false, &mut out)?;
    let t = out.trim();
    (!t.is_empty()).then(|| format!(r#"<span class="m">{t}</span>"#))
}

fn text_children(e: ElementRef, script: bool, out: &mut String) -> Option<()> {
    e.child_elements().try_for_each(|c| text_node(c, script, out))
}

fn text_node(e: ElementRef, script: bool, out: &mut String) -> Option<()> {
    let class = e.attr("class").unwrap_or("");
    let variant = e.attr("mathvariant").unwrap_or("");
    if class.contains("mathcal") || class.contains("mathscript") || class.contains("mathbb")
        || !matches!(variant, "" | "normal" | "italic" | "bold")
    {
        return None;
    }
    let kids: Vec<ElementRef> = e.child_elements().collect();
    match e.value().name() {
        "annotation" | "annotation-xml" => {}
        "semantics" | "mrow" | "mstyle" | "mpadded" => text_children(e, script, out)?,
        "mspace" => {
            if !script {
                out.push(' ');
            }
        }
        "mi" | "mn" | "mtext" => {
            let mut t = common(&e.text().collect::<String>());
            let letters: Vec<_> = t.chars().map(plain_letter).collect();
            let mut face = None;
            if let Some(Some((_, f))) = letters.first() {
                // Un seul style par élément, comme le produit LaTeXML.
                if letters.iter().any(|l| l.is_none_or(|(_, g)| g != *f)) {
                    return None;
                }
                face = Some(*f);
                t = letters.iter().flatten().map(|l| l.0).collect();
            }
            if !t.chars().all(is_safe) {
                return None;
            }
            let esc = encode_text(&t);
            let single = t.chars().count() == 1;
            let italic = e.value().name() == "mi"
                && (variant == "italic" || (single && variant.is_empty()))
                && !class.contains("upright");
            let bold = variant == "bold" || class.contains("ltx_font_bold");
            let mut s = if italic { format!("<i>{esc}</i>") } else { esc.to_string() };
            if let Some(f) = face {
                s = if f.italic { format!("<i>{esc}</i>") } else { esc.to_string() };
                if let Some((open, close)) = f.family {
                    s = format!("{open}{s}{close}");
                }
            }
            if bold || face.is_some_and(|f| f.bold) {
                s = format!("<b>{s}</b>");
            }
            out.push_str(&s);
        }
        "mo" => {
            let t = common(e.text().collect::<String>().trim());
            if !t.chars().all(is_safe) {
                return None;
            }
            // Délimiteurs agrandis : seule l'image les rend correctement.
            if e.attr("maxsize").is_some_and(|m| m.trim_end_matches("em").parse::<f64>().is_ok_and(|v| v > 1.0)) {
                return None;
            }
            let binary = matches!(t.as_str(), "=" | "<" | ">" | "≤" | "≥" | "≠" | "≈" | "+" | "−" | "-" | "±" | "×" | ":=" | "→" | "<=" | ">=" | "~" | "≡" | "←" | "↔" | "∩");
            let sign = matches!(t.as_str(), "+" | "−" | "-" | "±");
            let shown = encode_text(if t == "-" { "−" } else { &t }).to_string();
            let before = out.trim_end();
            let prefix = before.is_empty()
                || before.ends_with(['(', '[', ',', '=', '|', '−', '≤', '≥', '≈'])
                || before.ends_with("&lt;")
                || before.ends_with("&gt;");
            if script || !binary || (sign && prefix) {
                out.push_str(&shown);
                if !script && matches!(t.as_str(), "," | ";") {
                    out.push(' ');
                }
            } else {
                // Insécable avant l'opérateur : la coupure se fait après lui.
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push_str(&format!("\u{a0}{shown} "));
            }
        }
        name @ ("msub" | "msup") if kids.len() == 2 && !script => {
            text_node(kids[0], false, out)?;
            let mut s = String::new();
            text_node(kids[1], true, &mut s)?;
            if name == "msup" && !s.is_empty() && s.chars().all(|c| c == '′') {
                out.push_str(&s);
            } else {
                let tag = if name == "msub" { "sub" } else { "sup" };
                out.push_str(&format!("<{tag}>{s}</{tag}>"));
            }
        }
        "msubsup" if kids.len() == 3 && !script => {
            text_node(kids[0], false, out)?;
            let (mut low, mut high) = (String::new(), String::new());
            text_node(kids[1], true, &mut low)?;
            text_node(kids[2], true, &mut high)?;
            // Un prime reste collé à la lettre ; ailleurs, l'indice précède l'exposant.
            if !high.is_empty() && high.chars().all(|c| c == '′') {
                out.push_str(&format!("{high}<sub>{low}</sub>"));
            } else {
                out.push_str(&format!("<sub>{low}</sub><sup>{high}</sup>"));
            }
        }
        "mphantom" if kids.is_empty() => {}
        // Fractions, racines, accents, indices imbriqués...
        _ => return None,
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use scraper::{Html, Selector};

    fn inline(html: &str) -> String {
        let d = Html::parse_fragment(html);
        let m = d.select(&Selector::parse("math").unwrap()).next().unwrap();
        MathBank::new(MathMode::Png, 26.0).inline(m)
    }

    #[test]
    fn simple_formula_becomes_text() {
        let h = inline(r#"<math alttext="x_{i}\leq 0.05"><semantics><mrow><msub><mi>x</mi><mi>i</mi></msub><mo>≤</mo><mn>0.05</mn></mrow><annotation encoding="application/x-tex">zzz</annotation></semantics></math>"#);
        assert_eq!(h, "<span class=\"m\"><i>x</i><sub><i>i</i></sub>\u{a0}≤ 0.05</span>");
    }

    #[test]
    fn styled_letters_become_text() {
        for (h, want) in [
            ("<mi>𝐁</mi>", "<b>B</b>"),
            ("<mi>𝑪</mi>", "<b><i>C</i></b>"),
            ("<mi>𝖧</mi>", "<span class=\"sf\">H</span>"),
            ("<mi>𝙱</mi>", "<code>B</code>"),
            ("<mi>𝝁</mi>", "<b><i>μ</i></b>"),
            ("<mn>𝟏𝟎</mn>", "<b>10</b>"),
            ("<mn>2.3</mn><mo>⋅</mo><msup><mn>10</mn><mn>19</mn></msup>", "2.3·10<sup>19</sup>"),
            ("<msubsup><mi>e</mi><mn>1</mn><mi>cmp</mi></msubsup>", "<i>e</i><sub>1</sub><sup>cmp</sup>"),
            ("<msubsup><mi>x</mi><mi>i</mi><mo>′</mo></msubsup>", "<i>x</i>′<sub><i>i</i></sub>"),
        ] {
            assert_eq!(inline(&format!("<math alttext=\"x\">{h}</math>")), format!("<span class=\"m\">{want}</span>"));
        }
        for h in ["<mi>𝒳</mi>", "<mi>𝔻</mi>", "<mi>𝔇</mi>"] {
            assert!(inline(&format!("<math alttext=\"\\mathcal{{X}}\">{h}</math>")).starts_with("<img"));
        }
    }

    #[test]
    fn unary_minus_is_tight() {
        assert_eq!(inline(r#"<math alttext="-1"><mo>−</mo><mn>1</mn></math>"#), r#"<span class="m">−1</span>"#);
    }

    #[test]
    fn complex_or_rare_glyphs_become_images() {
        for h in [
            r#"<math alttext="\frac{a}{b}"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"#,
            r#"<math alttext="x\in A"><mi>x</mi><mo>∈</mo><mi>A</mi></math>"#,
            r#"<math alttext="\mathbb{E}"><mi>𝔼</mi></math>"#,
        ] {
            assert!(inline(h).starts_with("<img"), "{h}");
        }
    }

    #[test]
    fn wide_display_is_split_to_fit() {
        let mut b = MathBank::new(MathMode::Png, 26.0);
        let long = (0..12).map(|i| format!("\\alpha_{{{i}}}\\beta")).collect::<Vec<_>>().join(" + ");
        let lines = b.display(&[vec![format!("y = {long}")]], "");
        assert!(lines.len() > 1);
        assert!(b.formulas.iter().all(|f| f.list.width * SCALE <= 26.0 * 1.12));
        assert!(!lines[0].1 && lines[1].1);
    }

    #[test]
    fn png_is_valid_four_bit_gray() {
        let mut b = MathBank::new(MathMode::Png, 26.0);
        b.display(&[vec!["\\sqrt{2}".into()]], "");
        let files = b.render(|_| true).unwrap();
        let d = png::Decoder::new(std::io::Cursor::new(&files[0].1)).read_info().unwrap();
        assert_eq!(d.info().bit_depth, png::BitDepth::Four);
    }
}
