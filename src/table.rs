//! Dessine un tableau en image, pour les liseuses qui affichent mal les tableaux.

use crate::math::MathBank;
use anyhow::Result;
use regex::Regex;
use resvg::tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};
use std::sync::LazyLock;

pub struct Cell {
    /// Contenu XHTML produit par la conversion.
    pub html: String,
    pub header: bool,
    /// Ne se coupe pas : nombre, formule courte.
    pub solid: bool,
    pub align: Align,
    pub top: bool,
    pub bottom: bool,
    pub cols: usize,
    pub rows: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Picture {
    pub png: Vec<u8>,
    /// Largeur en em du texte du livre.
    pub width: f64,
    pub height: f64,
}

/// Taille du texte d'un tableau par rapport à celui du livre, comme dans la feuille de style.
const SIZE: f64 = 0.85;
/// Pixels par em du tableau, accordés aux images de formules.
const PX: f64 = 34.0;
const MAX_PX: f64 = 2000.0;
/// Réduction admise avant de passer du texte à la ligne.
const SHRINK: f64 = 0.62;
/// Hauteur maximale d'une image, en largeurs d'écran : au-delà, le tableau est réparti sur plusieurs.
const TALLEST: f64 = 1.15;
const GAP: f64 = 0.8;
const PAD_Y: f64 = 0.16;
const LEADING: f64 = 1.25;
const ASCENT: f64 = 0.92;
const DESCENT: f64 = LEADING - ASCENT;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Font {
    Text,
    Bold,
    Italic,
    BoldItalic,
    MathItalic,
    MathBoldItalic,
    Sans,
    SansBold,
    Mono,
    Symbols,
    Main,
}

static FACES: LazyLock<Vec<Face<'static>>> = LazyLock::new(|| {
    let katex = |name: &str| {
        let data = ratex_katex_fonts::ttf_bytes(name).expect("police KaTeX intégrée");
        let data: &'static [u8] = Box::leak(data.into_owned().into_boxed_slice());
        Face::parse(data, 0).expect("police valide")
    };
    let stix = |data: &'static [u8]| Face::parse(data, 0).expect("police valide");
    vec![
        stix(include_bytes!("../web/fonts/STIX2Text-Regular.otf")),
        stix(include_bytes!("../web/fonts/STIX2Text-Bold.otf")),
        katex("KaTeX_Main-Italic.ttf"),
        katex("KaTeX_Main-BoldItalic.ttf"),
        katex("KaTeX_Math-Italic.ttf"),
        katex("KaTeX_Math-BoldItalic.ttf"),
        katex("KaTeX_SansSerif-Regular.ttf"),
        katex("KaTeX_SansSerif-Bold.ttf"),
        katex("KaTeX_Typewriter-Regular.ttf"),
        katex("KaTeX_AMS-Regular.ttf"),
        katex("KaTeX_Main-Regular.ttf"),
    ]
});

#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
    sans: bool,
    mono: bool,
    small_caps: bool,
    /// Taille et décalage vers le haut, en em.
    scale: Option<f64>,
    raise: f64,
}

impl Style {
    fn size(self) -> f64 {
        self.scale.unwrap_or(1.0)
    }
}

#[derive(Clone)]
enum Atom {
    Glyph { font: Font, glyph: GlyphId, size: f64, raise: f64, slant: bool },
    Blank,
    Formula(usize),
}

/// Suite d'éléments insécables, chacun avec sa largeur.
type Word = Vec<(Atom, f64)>;

fn width(w: &Word) -> f64 {
    w.iter().map(|a| a.1).sum()
}

const SPACE: f64 = 0.25;

/// Paragraphes d'une cellule, découpés en mots ; `None` si elle contient ce qu'on ne sait pas dessiner.
fn words(html: &str, bank: &MathBank) -> Option<Vec<Vec<Word>>> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    static FORMULA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"src="math/m(\d+)\."#).unwrap());
    static MARGIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"margin-right:([0-9.]+)em").unwrap());
    let mut lines: Vec<Vec<Word>> = vec![vec![]];
    let mut word: Word = vec![];
    let mut stack = vec![Style::default()];
    let mut at = 0;
    let mut cells = 0;
    let end = html.len();
    for (from, to) in TAG.find_iter(html).map(|m| (m.start(), m.end())).chain([(end, end)]) {
        let style = *stack.last()?;
        for c in html_escape::decode_html_entities(&html[at..from]).chars() {
            if c.is_whitespace() && c != '\u{a0}' && c != '\u{202f}' {
                if !word.is_empty() {
                    lines.last_mut()?.push(std::mem::take(&mut word));
                }
            } else {
                glyph(c, style, &mut word)?;
            }
        }
        at = to;
        let tag = &html[from..to];
        let name = tag.trim_start_matches(['<', '/']).split([' ', '>', '/']).next().unwrap_or("");
        let closing = tag.starts_with("</");
        let mut split = false;
        match name {
            "" => split = true,
            "img" => {
                let i = FORMULA.captures(tag)?[1].parse().ok()?;
                word.push((Atom::Formula(i), bank.size(i)?.0));
                if let Some(m) = MARGIN.captures(tag) {
                    word.push((Atom::Blank, m[1].parse().ok()?));
                }
            }
            "math" | "svg" | "pre" => return None,
            "br" | "p" | "div" | "table" | "tr" | "li" => split = true,
            // Un tableau dans une cellule ne sert souvent qu'à aller à la ligne.
            "td" | "th" if !closing => {
                cells += 1;
                if cells > 1 {
                    return None;
                }
            }
            _ => {}
        }
        if name == "tr" {
            cells = 0;
        }
        if split {
            if !word.is_empty() {
                lines.last_mut()?.push(std::mem::take(&mut word));
            }
            if !lines.last()?.is_empty() {
                lines.push(vec![]);
            }
        }
        if closing {
            if stack.len() > 1 {
                stack.pop();
            }
        } else if !tag.is_empty() && !tag.ends_with("/>") {
            let mut s = style;
            match name {
                "b" | "strong" => s.bold = true,
                "i" | "em" => s.italic = true,
                "code" => s.mono = true,
                "span" if tag.contains("class=\"sf\"") => s.sans = true,
                "span" if tag.contains("class=\"sc\"") => s.small_caps = true,
                "sub" | "sup" => {
                    s.raise += s.size() * if name == "sub" { -0.18 } else { 0.36 };
                    s.scale = Some(s.size() * 0.7);
                }
                _ => {}
            }
            stack.push(s);
        }
    }
    if lines.len() > 1 && lines.last()?.is_empty() {
        lines.pop();
    }
    Some(lines)
}

fn glyph(c: char, s: Style, word: &mut Word) -> Option<()> {
    let c = match c {
        '\u{a0}' | '\u{202f}' => {
            word.push((Atom::Blank, SPACE * s.size()));
            return Some(());
        }
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{fe0e}' | '\u{fe0f}' | '\u{feff}' => return Some(()),
        '✗' | '✘' | '✕' | '✖' => '×',
        '✔' => '✓',
        '\u{2010}' | '\u{2011}' => '-',
        c => c,
    };
    let (c, size) = if s.small_caps && c.is_lowercase() {
        (c.to_uppercase().next()?, s.size() * 0.8)
    } else {
        (c, s.size())
    };
    use Font::*;
    // (police, penchée artificiellement)
    let wanted: &[(Font, bool)] = match (s.mono, s.sans, s.bold, s.italic) {
        (true, ..) => &[(Mono, false)],
        (_, true, false, _) => &[(Sans, false)],
        (_, true, true, _) => &[(SansBold, false)],
        (_, _, false, true) if c.is_ascii_digit() => &[(Italic, false)],
        (_, _, false, true) => &[(MathItalic, false), (Italic, false), (Text, true)],
        (_, _, true, true) => &[(MathBoldItalic, false), (BoldItalic, false), (Bold, true)],
        (_, _, true, false) => &[(Bold, false)],
        _ => &[],
    };
    let (font, slant, glyph) = wanted
        .iter()
        .copied()
        .chain([(Text, s.italic), (Main, false), (Symbols, false), (MathItalic, false)])
        .find_map(|(f, slant)| Some((f, slant, FACES[f as usize].glyph_index(c)?)))?;
    let face = &FACES[font as usize];
    let advance = face.glyph_hor_advance(glyph)? as f64 / face.units_per_em() as f64 * size;
    word.push((Atom::Glyph { font, glyph, size, raise: s.raise, slant }, advance));
    Some(())
}

/// Une ligne prête à dessiner.
struct Line {
    words: Vec<Word>,
    width: f64,
    ascent: f64,
    descent: f64,
}

fn line(words: Vec<Word>, bank: &MathBank) -> Line {
    let (mut ascent, mut descent) = (ASCENT, DESCENT);
    for (a, _) in words.iter().flatten() {
        if let Atom::Formula(i) = a
            && let Some((_, h, d)) = bank.size(*i) {
                ascent = ascent.max(h - d + 0.08);
                descent = descent.max(d + 0.08);
            }
    }
    let width = words.iter().map(width).sum::<f64>() + SPACE * words.len().saturating_sub(1) as f64;
    Line { words, width, ascent, descent }
}

fn wrap(paragraphs: Vec<Vec<Word>>, max: f64, bank: &MathBank) -> Vec<Line> {
    let mut out = vec![];
    for p in paragraphs {
        let (mut cur, mut w) = (vec![], 0.0);
        for word in p {
            let ww = width(&word);
            if !cur.is_empty() && w + SPACE + ww > max + 1e-6 {
                out.push(line(std::mem::take(&mut cur), bank));
                w = 0.0;
            }
            w += ww + if cur.is_empty() { 0.0 } else { SPACE };
            cur.push(word);
        }
        out.push(line(cur, bank));
    }
    out
}

struct Placed {
    row: usize,
    col: usize,
    cell: Cell,
    lines: Vec<Line>,
}

impl Placed {
    fn height(&self) -> f64 {
        self.lines.iter().map(|l| l.ascent + l.descent).sum::<f64>() + 2.0 * PAD_Y
    }
}

/// Répartit `need` en trop sur les colonnes que couvre une cellule fusionnée.
fn widen(cols: &mut [f64], need: f64) {
    let missing = need - cols.iter().sum::<f64>() - GAP * (cols.len() - 1) as f64;
    if missing > 0.0 {
        let share = missing / cols.len() as f64;
        cols.iter_mut().for_each(|c| *c += share);
    }
}

/// Dessine le tableau sur une ou plusieurs images. `Ok(None)` : il contient ce qu'on ne sait pas dessiner.
pub fn draw(rows: &[Vec<Cell>], bank: &MathBank, line_em: f64) -> Result<Option<Vec<Picture>>> {
    // Place de chaque cellule, en tenant compte des cellules fusionnées venues d'au-dessus.
    let mut busy: Vec<usize> = vec![];
    let mut cells = vec![];
    for (r, row) in rows.iter().enumerate() {
        let mut c = 0;
        for cell in row {
            while busy.get(c).is_some_and(|&until| until > r) {
                c += 1;
            }
            busy.resize(busy.len().max(c + cell.cols), 0);
            let last = (r + cell.rows).min(rows.len());
            busy[c..c + cell.cols].fill(last);
            let Some(text) = words(&cell.html, bank) else { return Ok(None) };
            cells.push((r, c, cell, last - r, text));
            c += cell.cols;
        }
    }
    if busy.is_empty() {
        return Ok(None);
    }

    // Largeurs minimale (mot le plus long) et idéale (sans retour à la ligne) des colonnes.
    let n = busy.len();
    let (mut least, mut ideal) = (vec![0.0f64; n], vec![0.0f64; n]);
    cells.sort_by_key(|(r, c, cell, ..)| (cell.cols, *r, *c));
    for (_, c, cell, _, text) in &cells {
        let full = text
            .iter()
            .map(|p| p.iter().map(width).sum::<f64>() + SPACE * p.len().saturating_sub(1) as f64)
            .fold(0.0, f64::max);
        let word = text.iter().flatten().map(width).fold(0.0, f64::max);
        let span = *c..c + cell.cols;
        widen(&mut least[span.clone()], if cell.solid { full } else { word });
        widen(&mut ideal[span], full);
    }
    let sum = |v: &[f64]| v.iter().sum::<f64>() + GAP * n as f64;
    let room = line_em / SHRINK;
    let k = if sum(&ideal) <= room { 1.0 } else { ((room - sum(&least)) / (sum(&ideal) - sum(&least))).clamp(0.0, 1.0) };
    let cols: Vec<f64> = least.iter().zip(&ideal).map(|(a, b)| a + (b - a).max(0.0) * k).collect();
    let left: Vec<f64> = cols.iter().scan(0.0, |x, w| Some(std::mem::replace(x, *x + w + GAP))).chain([sum(&cols)]).collect();
    let total = sum(&cols);

    let mut placed: Vec<Placed> = vec![];
    let mut heights = vec![0.0f64; rows.len()];
    for (row, col, cell, span, text) in cells {
        let max = left[col + cell.cols] - left[col] - GAP;
        let cell = Cell { html: String::new(), rows: span, ..*cell };
        placed.push(Placed { row, col, cell, lines: wrap(text, max, bank) });
    }
    placed.sort_by_key(|p| p.cell.rows);
    for p in &placed {
        let own = p.row..p.row + p.cell.rows;
        let missing = p.height() - heights[own.clone()].iter().sum::<f64>();
        if missing > 0.0 {
            heights[own.end - 1] += missing;
        }
    }

    // Lignes d'en-tête, répétées en haut de chaque image.
    let mut header = rows.iter().take_while(|r| r.iter().all(|c| c.header)).count();
    if header * 3 > rows.len() || placed.iter().any(|p| p.row < header && p.row + p.cell.rows > header) {
        header = 0;
    }
    let head: f64 = heights[..header].iter().sum();
    let tallest = total.max(line_em / SIZE) * TALLEST;
    let mut parts = vec![];
    let (mut start, mut cut, mut h) = (0, 0, 0.0);
    for r in 0..rows.len() {
        // On ne coupe pas au milieu d'une cellule fusionnée.
        if r > header.max(start) && !placed.iter().any(|p| p.row < r && p.row + p.cell.rows > r) {
            cut = r;
        }
        h += heights[r];
        if h > tallest && cut > start {
            parts.push(start..cut);
            start = cut;
            h = head + heights[start..=r].iter().sum::<f64>();
        }
    }
    parts.push(start..rows.len());

    let px = PX.min(MAX_PX / total);
    let mut out = vec![];
    for part in parts {
        let shown: Vec<usize> = if part.start == 0 { part.collect() } else { (0..header).chain(part).collect() };
        out.push(paint(&placed, &shown, &heights, &left, px, bank)?);
    }
    Ok(Some(out))
}

struct Outline(PathBuilder, Transform);

impl Outline {
    fn map(&self, x: f32, y: f32) -> (f32, f32) {
        let mut p = resvg::tiny_skia::Point::from_xy(x, y);
        self.1.map_point(&mut p);
        (p.x, p.y)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.map(x, y);
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.map(x, y);
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let ((a, b), (x, y)) = (self.map(a, b), self.map(x, y));
        self.0.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let ((a, b), (c, d), (x, y)) = (self.map(a, b), self.map(c, d), self.map(x, y));
        self.0.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn paint(placed: &[Placed], shown: &[usize], heights: &[f64], left: &[f64], px: f64, bank: &MathBank) -> Result<Picture> {
    let edge = 0.08; // de quoi loger les filets
    let mut top = vec![None; heights.len()];
    let mut y = edge;
    for &r in shown {
        top[r] = Some(y);
        y += heights[r];
    }
    let (w, h) = (left[left.len() - 1], y + edge);
    let (wp, hp) = ((w * px).ceil().max(1.0) as u32, (h * px).ceil().max(1.0) as u32);
    let mut pix = Pixmap::new(wp, hp).ok_or_else(|| anyhow::anyhow!("dimensions de tableau invalides"))?;
    pix.fill(resvg::tiny_skia::Color::WHITE);
    let mut ink = Outline(PathBuilder::new(), Transform::identity());
    let mut formulas = vec![];
    let rule = (px / 20.0).round().max(1.0);
    let mut rules = vec![];
    for p in placed {
        let Some(y0) = top[p.row] else { continue };
        let (x0, x1) = (left[p.col], left[p.col + p.cell.cols]);
        let y1 = y0 + heights[p.row..p.row + p.cell.rows].iter().sum::<f64>();
        rules.extend([(p.cell.top, y0), (p.cell.bottom, y1)].into_iter().filter(|b| b.0).map(|b| (x0, x1, b.1)));
        let mut y = y0 + PAD_Y;
        for l in &p.lines {
            let slack = x1 - x0 - GAP - l.width;
            let mut x = x0 + GAP / 2.0
                + match p.cell.align {
                    Align::Left => 0.0,
                    Align::Center => slack / 2.0,
                    Align::Right => slack,
                };
            let base = y + l.ascent;
            for word in &l.words {
                for (atom, advance) in word {
                    match atom {
                        Atom::Blank => {}
                        Atom::Formula(i) => formulas.push((*i, x, base)),
                        Atom::Glyph { font, glyph, size, raise, slant } => {
                            let face = &FACES[*font as usize];
                            let k = (size * px / face.units_per_em() as f64) as f32;
                            let skew = if *slant { 0.2 * k } else { 0.0 };
                            ink.1 = Transform::from_row(k, 0.0, skew, -k, (x * px) as f32, ((base - raise) * px) as f32);
                            face.outline_glyph(*glyph, &mut ink);
                        }
                    }
                    x += advance;
                }
                x += SPACE;
            }
            y += l.ascent + l.descent;
        }
    }
    let black = Paint { anti_alias: true, ..Default::default() };
    if let Some(path) = ink.0.finish() {
        pix.fill_path(&path, &black, FillRule::Winding, Transform::identity(), None);
    }
    for (x0, x1, y) in rules {
        let y = (y * px).round().min(hp as f64 - rule);
        if let Some(r) = Rect::from_xywh((x0 * px) as f32, y as f32, ((x1 - x0) * px) as f32, rule as f32) {
            pix.fill_rect(r, &black, Transform::identity(), None);
        }
    }
    let gray = pix.data().chunks(4).map(|p| p[0]).collect();
    let mut img = image::GrayImage::from_raw(wp, hp, gray).ok_or_else(|| anyhow::anyhow!("tampon d'image invalide"))?;
    for (i, x, base) in formulas {
        let (f, depth) = bank.raster(i, px).map_err(|e| anyhow::anyhow!("formule d'un tableau : {e}"))?;
        let (dx, dy) = ((x * px).round() as i64, (base * px + depth).round() as i64 - f.height() as i64);
        for (fx, fy, p) in f.enumerate_pixels() {
            let (tx, ty) = (dx + fx as i64, dy + fy as i64);
            if (0..wp as i64).contains(&tx) && (0..hp as i64).contains(&ty) {
                let q = img.get_pixel_mut(tx as u32, ty as u32);
                q.0[0] = q.0[0].min(p.0[0]);
            }
        }
    }
    let png = crate::math::gray4(&img).map_err(|e| anyhow::anyhow!("image de tableau : {e}"))?;
    Ok(Picture { png, width: w * SIZE, height: h * SIZE })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::MathMode;

    fn cell(html: &str) -> Cell {
        Cell { html: html.into(), header: false, solid: false, align: Align::Left, top: false, bottom: false, cols: 1, rows: 1 }
    }

    fn run(rows: &[Vec<Cell>]) -> Option<Vec<Picture>> {
        draw(rows, &MathBank::new(MathMode::Png, 26.0), 26.0).unwrap()
    }

    #[test]
    fn draws_text_styles_and_merged_cells() {
        let rows = vec![
            vec![Cell { rows: 2, ..cell("<b>Modèle</b>") }, Cell { cols: 2, bottom: true, ..cell("a<sub>1</sub> ≤ <i>β</i> ✓ ✗") }],
            vec![cell("<code>x_y</code>"), cell("un<br/>deux")],
        ];
        let p = run(&rows).unwrap();
        assert_eq!(p.len(), 1);
        let img = image::load_from_memory(&p[0].png).unwrap().to_luma8();
        assert!(img.pixels().any(|p| p.0[0] == 0));
        assert!((img.width() as f64 / PX * SIZE - p[0].width).abs() < 0.1);
    }

    #[test]
    fn long_tables_are_split_and_repeat_their_header() {
        let mut rows = vec![vec![Cell { header: true, ..cell("Nom") }, Cell { header: true, ..cell("Valeur") }]];
        rows.extend((0..90).map(|i| vec![cell(&format!("ligne {i}")), cell("1,5")]));
        let p = run(&rows).unwrap();
        assert!(p.len() > 2, "{}", p.len());
        assert!(p.iter().all(|p| p.height <= 26.0 * TALLEST + 0.2));
    }

    #[test]
    fn wide_tables_wrap_their_sentences() {
        let long = "une phrase assez longue pour devoir passer à la ligne plusieurs fois de suite";
        let p = run(&[vec![cell(long), cell(long), cell("12")]]).unwrap();
        assert!(p[0].width <= 26.0 / SHRINK * SIZE + 0.1, "{}", p[0].width);
    }

    #[test]
    fn unknown_glyphs_and_figures_are_refused() {
        assert!(run(&[vec![cell("表")]]).is_none());
        assert!(run(&[vec![cell(r#"<img src="img/f0@"/>"#)]]).is_none());
    }
}
