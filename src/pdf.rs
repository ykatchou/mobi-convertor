//! PDF -> HTML simple : le texte courant est recoulé, tout le reste (équations, tableaux, figures)
//! est découpé en image à sa place dans la page, pour ne rien perdre.

use crate::host;
use crate::figures::render_page;
use crate::math::gray4;
use anyhow::{Result, anyhow, bail};
use hayro::hayro_syntax::Pdf;
use html_escape::encode_text;
use image::{ImageFormat, RgbImage, imageops};
use pdf_inspector::{TextItem, types::ItemType};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::LazyLock;

/// Pixels par point : 216 dpi.
const SCALE: f32 = 3.0;

static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:Appendix )?((?:\d{1,2}|[A-Z])(?:\.\d{1,2})*)\.?\s+\p{Lu}").unwrap());
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(abstract|introduction|references|bibliography|acknowledge?ments?|appendix|appendices|conclusions?|discussion|related work)\.?$").unwrap()
});
static CAPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(Figure|Fig\.|Table|Algorithm)\s*\d+").unwrap());
static MATH_FONT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)cmmi|cmsy|cmex|cmbsy|cmmib|msam|msbm|eufm|rsfs|euler|stmary|wasy|symbol|math|mtmi|mtsy|rmtmi|txsy|txmi|pxsy|pxmi|esint|bbm|dsrom").unwrap()
});

/// Morceaux de texte de même ligne, dans une même colonne.
struct Line {
    items: Vec<TextItem>,
    /// Ligne de base.
    y: f32,
    x0: f32,
    x1: f32,
    size: f32,
    text: String,
}

#[derive(Clone, Copy, Debug)]
struct Column {
    left: f32,
    right: f32,
}

/// Suite verticale de lignes, et la hauteur de page qu'elle occupe.
struct Flow {
    col: Column,
    lines: Vec<Line>,
    from: f32,
    to: f32,
}

/// Contenu d'une page et ses dimensions.
type Page = (Vec<Flow>, (f32, f32));

enum Block {
    Heading(u8, String),
    Para { html: String, open: bool },
    Note(String),
    Image(String),
}

fn is_math(i: &TextItem) -> bool {
    MATH_FONT.is_match(&i.font)
}

fn mode(values: impl Iterator<Item = (f32, usize)>) -> f32 {
    let mut count: HashMap<i32, usize> = HashMap::new();
    values.for_each(|(v, n)| *count.entry((v * 2.0).round() as i32).or_default() += n);
    count.into_iter().max_by_key(|&(v, n)| (n, v)).map_or(0.0, |(v, _)| v as f32 / 2.0)
}

impl Line {
    fn new(mut items: Vec<TextItem>) -> Self {
        items.sort_by(|a, b| a.x.total_cmp(&b.x));
        let size = mode(items.iter().map(|i| (i.font_size, i.text.trim().chars().count())));
        let y = mode(items.iter().filter(|i| i.font_size > size * 0.85).map(|i| (i.y, i.text.trim().chars().count())));
        let x0 = items.iter().map(|i| i.x).fold(f32::MAX, f32::min);
        let x1 = items.iter().map(|i| i.x + i.width).fold(f32::MIN, f32::max);
        let mut text = String::new();
        let mut end = x0;
        for i in &items {
            if i.x - end > size.min(i.font_size) * 0.13 && !text.ends_with(' ') {
                text.push(' ');
            }
            text.push_str(&i.text);
            end = i.x + i.width;
        }
        Self { items, y, x0, x1, size, text: text.split_whitespace().collect::<Vec<_>>().join(" ") }
    }

    fn bold(&self) -> bool {
        let all: usize = self.items.iter().map(|i| i.text.trim().len()).sum();
        let bold: usize = self.items.iter().filter(|i| i.is_bold).map(|i| i.text.trim().len()).sum();
        bold * 10 >= all * 8
    }

    /// Part des caractères qui sont des lettres de texte ordinaire.
    fn wordiness(&self) -> f32 {
        let all = self.items.iter().flat_map(|i| i.text.chars()).filter(|c| !c.is_whitespace()).count();
        let words = self
            .items
            .iter()
            .filter(|i| !is_math(i))
            .flat_map(|i| i.text.split_whitespace())
            .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
            .map(|w| w.chars().count())
            .sum::<usize>();
        words as f32 / all.max(1) as f32
    }

    /// Plus grand blanc intérieur, en em : révèle les cellules d'un tableau.
    fn widest_gap(&self) -> f32 {
        let mut end = self.x0;
        let mut gap: f32 = 0.0;
        for i in &self.items {
            gap = gap.max(i.x - end);
            end = end.max(i.x + i.width);
        }
        gap / self.size.max(1.0)
    }

    fn top(&self) -> f32 {
        self.items.iter().map(|i| i.y + i.font_size * 0.8).fold(f32::MIN, f32::max)
    }

    fn bottom(&self) -> f32 {
        self.items.iter().map(|i| i.y - i.font_size * 0.25).fold(f32::MAX, f32::min)
    }

    /// HTML de la ligne : italique, gras, indices et exposants.
    fn html(&self) -> String {
        let mut out = String::new();
        let mut end = self.x0;
        for i in &self.items {
            let gap = i.x - end > self.size.min(i.font_size) * 0.13;
            if (gap || i.text.starts_with(' ')) && !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            end = i.x + i.width;
            let t = i.text.trim();
            if t.is_empty() {
                continue;
            }
            let mut s = encode_text(t).into_owned();
            if i.is_italic || (is_math(i) && t.chars().all(|c| c.is_alphabetic())) {
                s = format!("<i>{s}</i>");
            }
            if i.is_bold {
                s = format!("<b>{s}</b>");
            }
            if i.font_size < self.size * 0.85 {
                let shift = (i.y - self.y) / self.size;
                if shift > 0.15 {
                    s = format!("<sup>{s}</sup>");
                } else if shift < -0.05 {
                    s = format!("<sub>{s}</sub>");
                }
            }
            out.push_str(&s);
            if i.text.ends_with(' ') {
                out.push(' ');
            }
        }
        out.trim().replace("</i> <i>", " ").replace("</b> <b>", " ").replace("</i><i>", "").replace("</b><b>", "")
    }
}

/// Les accents mathématiques larges (D̃) sont des caractères isolés, à une hauteur à eux, auxquels
/// l'extraction colle parfois la suite du texte : on les rend à leur lettre et le texte à sa ligne.
fn attach_accents(items: Vec<TextItem>) -> Vec<TextItem> {
    let combining = |c: char| Some(match c {
        '˜' | '~' | '∼' => '\u{303}',
        'ˆ' | '^' => '\u{302}',
        '¯' => '\u{304}',
        '˙' => '\u{307}',
        'ˇ' => '\u{30c}',
        _ => return None,
    });
    let mut out: Vec<TextItem> = vec![];
    let mut pending = None;
    for mut i in items {
        if let Some((mark, y, x)) = pending.take()
            && i.x <= x + 4.0 && i.x + i.width >= x && f32::abs(i.y - y) < i.font_size
        {
            let at = i.text.chars().next().map_or(0, char::len_utf8);
            i.text.insert(at, mark);
        }
        let mark = i.text.trim_start().chars().next().filter(|_| is_math(&i)).and_then(combining);
        if let Some(mark) = mark {
            let rest: String = i.text.trim_start().chars().skip(1).skip_while(|c| ('\u{fe00}'..='\u{fe0f}').contains(c)).collect();
            let base = out.last_mut().filter(|p| p.page == i.page && (p.y - i.y).abs() < i.font_size && (p.x..=p.x + p.width + 1.0).contains(&i.x));
            // Un vrai opérateur (X ∼ P) reste sur la ligne de base, à côté de la lettre.
            match base {
                Some(b) if (b.y - i.y).abs() > 0.5 || i.x < b.x + b.width - 1.0 => {
                    b.text.push(mark);
                    (i.y, i.font_size, i.font) = (b.y, b.font_size, String::new());
                    i.x = i.x.max(b.x + b.width);
                    i.text = rest;
                }
                None if rest.trim().is_empty() && i.font_size > 0.0 && !"~∼^".contains(i.text.trim()) => {
                    pending = Some((mark, i.y, i.x));
                    continue;
                }
                _ => {}
            }
        }
        out.push(i);
    }
    out
}

/// Regroupe les morceaux par ligne de base ; indices et exposants rejoignent leur ligne.
fn lines(mut items: Vec<TextItem>) -> Vec<Line> {
    items.sort_by(|a, b| b.font_size.total_cmp(&a.font_size));
    let mut rows: Vec<(f32, f32, Vec<TextItem>)> = vec![];
    for i in items {
        let near = rows
            .iter_mut()
            .filter(|(y, size, _)| {
                let d = i.y - *y;
                if i.font_size < size * 0.85 { d > -size * 0.35 && d < size * 0.6 } else { d.abs() < size * 0.25 }
            })
            .min_by(|a, b| (a.0 - i.y).abs().total_cmp(&(b.0 - i.y).abs()));
        match near {
            Some(row) => row.2.push(i),
            None => rows.push((i.y, i.font_size, vec![i])),
        }
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Deux rangées presque à la même hauteur et qui ne se chevauchent pas : une seule ligne.
    let mut merged: Vec<(f32, f32, Vec<TextItem>)> = vec![];
    for row in rows {
        let apart = |a: &[TextItem], b: &[TextItem]| a.iter().all(|i| b.iter().all(|j| i.x + i.width <= j.x + 2.0 || j.x + j.width <= i.x + 2.0));
        match merged.last_mut() {
            Some(m) if m.0 - row.0 < m.1.max(row.1) * 0.5 && apart(&m.2, &row.2) => {
                if row.2.len() > m.2.len() {
                    (m.0, m.1) = (row.0, row.1);
                }
                m.2.extend(row.2);
            }
            _ => merged.push(row),
        }
    }
    merged.into_iter().map(|r| Line::new(r.2)).collect()
}

/// Blanc vertical central, si la page est sur deux colonnes.
fn gutter(items: &[TextItem], width: f32) -> Option<f32> {
    let total: usize = items.iter().map(|i| i.text.len()).sum();
    let crossing = |x: f32| -> usize { items.iter().filter(|i| i.x < x - 2.0 && i.x + i.width > x + 2.0).map(|i| i.text.len()).sum() };
    let best = (0..=20).map(|k| width * (0.45 + 0.005 * k as f32)).min_by_key(|&x| (crossing(x), ((x - width / 2.0).abs() * 10.0) as i32))?;
    // Sur une seule colonne, presque toutes les lignes traversent le milieu.
    let rows = |side: &dyn Fn(&TextItem) -> bool| items.iter().filter(|i| side(i)).map(|i| (i.y * 0.5) as i32).collect::<HashSet<_>>();
    let left = rows(&|i| i.x + i.width <= best + 2.0 && i.x + i.width > best - width * 0.05);
    let right = rows(&|i| i.x >= best - 2.0 && i.x < best + width * 0.05);
    (crossing(best) * 5 < total && left.len() >= 8 && right.len() >= 8).then_some(best)
}

/// Découpe une page en suites verticales de lignes, dans l'ordre de lecture.
fn flows(items: Vec<TextItem>, (width, height): (f32, f32)) -> Vec<Flow> {
    let span = |ls: &[Line], from: f32, to: f32| Column {
        left: ls.iter().filter(|l| l.x1 - l.x0 > (to - from) * 0.5).map(|l| l.x0).fold(to, f32::min).min(to - 1.0),
        right: ls.iter().map(|l| l.x1).fold(from, f32::max),
    };
    let Some(g) = gutter(&items, width) else {
        let ls = lines(items);
        let c = span(&ls, 0.0, width);
        return vec![Flow { col: c, lines: ls, from: height, to: 0.0 }];
    };
    // Les lignes qui traversent la gouttière (titre, grande figure) séparent la page en bandes.
    let mut bands: Vec<(bool, Vec<TextItem>)> = vec![];
    let mut wide: Vec<f32> = vec![];
    for i in &items {
        if i.x < g - 4.0 && i.x + i.width > g + 4.0 {
            wide.push(i.y);
        }
    }
    let is_wide = |i: &TextItem| wide.iter().any(|y| (y - i.y).abs() < i.font_size * 0.6);
    let mut sorted = items;
    sorted.sort_by(|a, b| b.y.total_cmp(&a.y));
    for i in sorted {
        let w = is_wide(&i);
        match bands.last_mut() {
            Some((k, v)) if *k == w => v.push(i),
            _ => bands.push((w, vec![i])),
        }
    }
    let mut out = vec![];
    // Chaque bande s'étend jusqu'au milieu du blanc qui la sépare de la suivante.
    let top = |v: &[TextItem]| v.iter().map(|i| i.y + i.font_size * 0.8).fold(0.0, f32::max);
    let tops: Vec<f32> = bands.iter().map(|b| top(&b.1)).collect();
    for (n, (w, band)) in bands.into_iter().enumerate() {
        let from = if n == 0 { height } else { tops[n] + 1.0 };
        let to = tops.get(n + 1).map_or(0.0, |t| t + 1.0);
        if w {
            let ls = lines(band);
            out.push(Flow { col: span(&ls, 0.0, width), lines: ls, from, to });
        } else {
            let (a, b): (Vec<_>, Vec<_>) = band.into_iter().partition(|i| i.x + i.width / 2.0 < g);
            for (part, x0, x1) in [(a, 0.0, g), (b, g, width)] {
                if !part.is_empty() {
                    let ls = lines(part);
                    out.push(Flow { col: span(&ls, x0, x1), lines: ls, from, to });
                }
            }
        }
    }
    out
}

struct Reader {
    body: f32,
    blocks: Vec<Block>,
    notes: Vec<Block>,
    /// Dans la bibliographie, le retrait est inversé.
    references: bool,
    words: HashSet<String>,
    last: Option<(f32, f32, bool)>,
}

impl Reader {
    fn close(&mut self) {
        if let Some(Block::Para { open, .. }) = self.blocks.last_mut() {
            *open = false;
        }
        self.blocks.append(&mut self.notes);
        self.last = None;
    }

    fn prose(&mut self, l: &Line, col: Column, note: bool) {
        let html = l.html();
        let store = if note { &mut self.notes } else { &mut self.blocks };
        if note {
            match store.last_mut() {
                Some(Block::Note(t)) if !l.text.starts_with(|c: char| c.is_ascii_digit() || "∗*†‡".contains(c)) => join(t, &html, &self.words),
                _ => store.push(Block::Note(html)),
            }
            return;
        }
        let indented = l.x0 > col.left + self.body * 0.8;
        let short = l.x1 < col.right - (col.right - col.left) * 0.06;
        let fresh = match self.last {
            _ if CAPTION.is_match(&l.text) => true,
            // Suite d'une colonne ou page précédente.
            None => l.text.starts_with(|c: char| c.is_uppercase()) && self.ended(),
            Some((y, size, _)) if y - l.y > size * 1.75 => true,
            Some((_, size, _)) if (size - l.size).abs() > 0.8 => true,
            Some(_) if self.references => l.text.starts_with('[') || !indented,
            Some((_, _, was_short)) if was_short => self.ended() || l.text.starts_with(|c: char| c.is_uppercase()),
            Some(_) => indented && self.ended(),
        };
        match self.blocks.last_mut() {
            Some(Block::Para { html: t, open: true }) if !fresh => join(t, &html, &self.words),
            _ => self.blocks.push(Block::Para { html, open: true }),
        }
        self.last = Some((l.y, l.size, short));
    }

    /// Le paragraphe en cours se termine-t-il par une fin de phrase ?
    fn ended(&self) -> bool {
        match self.blocks.last() {
            Some(Block::Para { html, open: true }) => {
                let t = Regex::new("<[^>]+>").unwrap().replace_all(html, "").into_owned();
                t.trim_end().ends_with(['.', ':', '?', '!', '”', '"', ')', '□', '■', ';'])
            }
            _ => true,
        }
    }
}

/// Ajoute une ligne à un paragraphe en recollant les mots coupés. Le vocabulaire de l'article
/// distingue une césure (« transfor-mer ») d'un mot composé (« English-to-German »).
fn join(para: &mut String, line: &str, words: &HashSet<String>) {
    if para.ends_with('-') && !para.ends_with(" -") && line.starts_with(|c: char| c.is_lowercase()) {
        let a: String = para.trim_end_matches('-').chars().rev().take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
        let b: String = line.chars().take_while(|c| c.is_alphabetic()).collect();
        let has = |w: &str| words.contains(&w.to_lowercase());
        if has(&format!("{a}{b}")) || !(has(&a) && has(&b)) {
            para.pop();
        }
    } else {
        para.push(' ');
    }
    para.push_str(line);
}

/// Niveau de titre éventuel d'une ligne.
fn heading(l: &Line, body: f32) -> Option<u8> {
    if l.text.chars().count() > 90 || CAPTION.is_match(&l.text) || l.wordiness() < 0.4 {
        return None;
    }
    let larger = l.size > body * 1.12;
    let letters = || l.text.chars().filter(|c| c.is_alphabetic());
    let capitals = letters().count() > 4 && letters().all(char::is_uppercase);
    if !larger && !l.bold() && !capitals {
        return None;
    }
    if NAMED.is_match(&l.text) {
        return Some(1);
    }
    let c = NUMBERED.captures(&l.text)?;
    Some((1 + c[1].matches('.').count() as u8).min(3))
}

/// Découpe une zone de la page, réduite à ce qui y est dessiné.
fn crop(page: &RgbImage, x0: f32, x1: f32, top: f32, bottom: f32, height: f32) -> Option<RgbImage> {
    let px = |v: f32, max: u32| ((v * SCALE).max(0.0) as u32).min(max);
    let (l, r) = (px(x0, page.width()), px(x1, page.width()));
    let (t, b) = (px(height - top, page.height()), px(height - bottom, page.height()));
    if r <= l + 6 || b <= t + 6 {
        return None;
    }
    let dark = |x: u32, y: u32| page.get_pixel(x, y).0.iter().any(|&c| c < 215);
    let rows: Vec<bool> = (t..b).map(|y| (l..r).any(|x| dark(x, y))).collect();
    // Une bande mince collée au bord est un reste de la ligne voisine (jambages, accents).
    let sliver = |it: &mut dyn Iterator<Item = &bool>| {
        let n = it.take_while(|&&r| r).count();
        if n < (4.0 * SCALE) as usize { n } else { 0 }
    };
    let (skip, cut) = (sliver(&mut rows.iter()), sliver(&mut rows.iter().rev()));
    let kept = &rows[skip..rows.len().saturating_sub(cut).max(skip)];
    // De simples filets ne méritent pas une image.
    if kept.iter().filter(|&&r| r).count() < (5.5 * SCALE) as usize {
        return None;
    }
    let first = t + (skip + kept.iter().position(|&r| r)?) as u32;
    let last = t + (skip + kept.iter().rposition(|&r| r)?) as u32;
    let ink = |x: &u32| (first..=last).any(|y| dark(*x, y));
    let (a, z) = (((l..r).find(ink)?, first), ((l..r).rev().find(ink)?, last));
    let l = a.0.saturating_sub(6);
    Some(imageops::crop_imm(page, l, a.1, (z.0 + 6).min(page.width()) - l, z.1 + 1 - a.1).to_image())
}

fn image_tag(img: &RgbImage, col: Column) -> Result<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let gray = img.pixels().all(|p| p.0[0].abs_diff(p.0[1]) < 12 && p.0[1].abs_diff(p.0[2]) < 12);
    let png = if gray {
        gray4(&image::DynamicImage::ImageRgb8(img.clone()).to_luma8()).map_err(|e| anyhow!(e))?
    } else {
        let mut out = Cursor::new(vec![]);
        img.write_to(&mut out, ImageFormat::Png)?;
        out.into_inner()
    };
    // `figure_tag` rapporte la largeur à 300 px ; on grossit un peu, une liseuse étant plus étroite qu'une page.
    let width = img.width() as f32 / SCALE / (col.right - col.left).max(1.0) * 300.0 * 1.3;
    Ok(format!("<figure><img width=\"{:.0}\" src=\"data:image/png;base64,{}\"/></figure>", width.max(60.0), STANDARD.encode(png)))
}

pub fn to_html(data: Vec<u8>) -> Result<String> {
    let items = pdf_inspector::extractor::extract_text_with_positions_mem(&data).map_err(|e| anyhow!("PDF illisible : {e}"))?;
    let items: Vec<TextItem> =
        attach_accents(items).into_iter().filter(|i| matches!(i.item_type, ItemType::Text) && i.rotation == 0.0 && !i.text.trim().is_empty()).collect();
    let pdf = Pdf::new(data).map_err(|e| anyhow!("PDF illisible ({e:?})"))?;
    let count = pdf.pages().len();
    if items.iter().map(|i| i.text.len()).sum::<usize>() < 200 * count.min(3) {
        bail!("ce PDF ne contient pas de texte : il s'agit sans doute de pages numérisées");
    }
    let body = mode(items.iter().map(|i| (i.font_size, i.text.trim().chars().count())));

    // Le premier et le dernier mot d'un morceau peuvent être coupés : on ne garde que les mots intérieurs.
    let words = items
        .iter()
        .flat_map(|i| {
            let w: Vec<&str> = i.text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect();
            w.get(1..w.len().saturating_sub(1)).unwrap_or(&[]).iter().map(|w| w.to_lowercase()).collect::<Vec<_>>()
        })
        .collect();

    let mut pages: Vec<Vec<TextItem>> = (0..count).map(|_| vec![]).collect();
    for i in items {
        if let Some(p) = pages.get_mut(i.page as usize - 1) {
            p.push(i);
        }
    }
    let mut pages: Vec<Page> = pages.into_iter().zip(pdf.pages().iter()).map(|(v, p)| (flows(v, p.render_dimensions()), p.render_dimensions())).collect();
    drop_running_heads(&mut pages);

    let title = title(&pages, body);
    let mut r = Reader { body, blocks: vec![], notes: vec![], references: false, words, last: None };
    let progress = host::Progress::new("Pages du PDF", count);
    for (n, (page, &(ref flows, (_, height)))) in pdf.pages().iter().zip(pages.iter()).enumerate() {
        progress.tick();
        let image = render_page(page, SCALE)?;
        for Flow { col, lines, from, to } in flows {
            let kinds = classify(lines, *col, body, height);
            // Bas de la dernière ligne de texte ; chaque zone entre deux lignes est examinée.
            let mut done = *from;
            let mut others: Vec<&Line> = vec![];
            for (k, l) in lines.iter().enumerate() {
                if kinds[k] == Kind::Other {
                    others.push(l);
                    continue;
                }
                zone(&mut r, &image, *col, (done, l.top()), height, &mut others)?;
                done = l.bottom();
                if n == 0 && title.contains(&l.text) {
                    continue;
                }
                match (kinds[k], heading(l, body)) {
                    (Kind::Prose, Some(level)) => {
                        r.close();
                        r.references = l.text.to_lowercase().contains("references") || l.text.to_lowercase().contains("bibliography");
                        r.blocks.push(Block::Heading(level, l.html().replace("<b>", "").replace("</b>", "")));
                    }
                    (kind, _) => r.prose(l, *col, kind == Kind::Note),
                }
            }
            zone(&mut r, &image, *col, (done, *to), height, &mut others)?;
            r.last = None;
        }
    }
    r.close();

    let mut out = format!("<html><head><title>{}</title></head><body><article>", encode_text(&title.join(" ")));
    for b in r.blocks {
        out += &match b {
            Block::Heading(n, t) => format!("<h{n}>{t}</h{n}>"),
            Block::Para { html, .. } => format!("<p>{html}</p>"),
            Block::Note(t) => format!("<blockquote><p>{t}</p></blockquote>"),
            Block::Image(t) => t,
        };
        out.push('\n');
    }
    Ok(out + "</article></body></html>")
}

/// Zone sans texte courant : équation, tableau, figure ou simple blanc.
/// Les lignes qui n'entrent pas dans l'image sont écrites telles quelles : rien ne doit disparaître.
fn zone(r: &mut Reader, page: &RgbImage, col: Column, (top, bottom): (f32, f32), height: f32, others: &mut Vec<&Line>) -> Result<()> {
    let image = if top - bottom < 6.0 { None } else { crop(page, col.left - 8.0, col.right + 8.0, top, bottom, height) };
    let shown = |l: &Line| image.is_some() && l.y < top && l.y + l.size * 0.4 > bottom;
    for l in others.drain(..).filter(|l| !shown(l) && l.text.chars().any(char::is_alphanumeric)) {
        r.prose(l, col, false);
    }
    if let Some(img) = &image {
        if let Some(Block::Para { open, .. }) = r.blocks.last_mut() {
            *open = false;
        }
        r.blocks.push(Block::Image(image_tag(img, col)?));
        r.last = None;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Prose,
    Note,
    Other,
}

fn classify(lines: &[Line], col: Column, body: f32, height: f32) -> Vec<Kind> {
    let width = col.right - col.left;
    let mut kinds: Vec<Kind> = vec![];
    for (k, l) in lines.iter().enumerate() {
        let near = k > 0 && kinds[k - 1] != Kind::Other && lines[k - 1].y - l.y < l.size * 1.75;
        let left = l.x0 < col.left + body * 2.5 || (near && (l.x0 - lines[k - 1].x0).abs() < body * 2.5);
        let full = l.x1 - l.x0 > width * 0.6;
        let prose = l.size > body * 0.6
            && l.widest_gap() < 2.2
            && (heading(l, body).is_some()
                || CAPTION.is_match(&l.text)
                || (full && l.wordiness() > 0.35)
                || (left && near && l.wordiness() > 0.2)
                || (left && l.wordiness() > 0.75 && l.text.split(' ').count() > 2)
                // Auteurs et affiliations, centrés sous le titre.
                || (l.size >= body * 0.95 && l.wordiness() > 0.85 && l.text.split(' ').count() > 1 && l.y > height * 0.6 && l.items.len() < 12));
        kinds.push(if !prose {
            Kind::Other
        } else if l.size < body * 0.93 && l.y < height * 0.3 && !CAPTION.is_match(&l.text) && full_page_notes(lines, k, body) {
            Kind::Note
        } else {
            Kind::Prose
        });
    }
    kinds
}

/// Une note de bas de page est suivie jusqu'en bas par des lignes aussi petites.
fn full_page_notes(lines: &[Line], from: usize, body: f32) -> bool {
    lines[from..].iter().all(|l| l.size < body * 0.93)
}

/// Lignes du titre : la plus grande police du haut de la première page.
fn title(pages: &[Page], body: f32) -> Vec<String> {
    let Some((flows, (_, height))) = pages.first() else { return vec![] };
    let top: Vec<&Line> = flows.iter().flat_map(|f| &f.lines).filter(|l| l.y > height * 0.5 && l.wordiness() > 0.5).collect();
    let max = top.iter().map(|l| l.size).fold(0.0, f32::max);
    if max < body * 1.15 {
        return vec![];
    }
    top.iter().filter(|l| l.size > max * 0.95).map(|l| l.text.clone()).collect()
}

/// Retire numéros de page, en-têtes et pieds répétés.
fn drop_running_heads(pages: &mut [Page]) {
    let edge = |l: &Line, h: f32| l.y > h * 0.9 || l.y < h * 0.1;
    let key = |l: &Line| l.text.chars().filter(|c| !c.is_ascii_digit()).collect::<String>().trim().to_string();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (flows, (_, h)) in pages.iter() {
        for l in flows.iter().flat_map(|f| &f.lines).filter(|l| edge(l, *h)) {
            *seen.entry(key(l)).or_default() += 1;
        }
    }
    for (flows, (_, h)) in pages.iter_mut() {
        for f in flows.iter_mut() {
            let (from, to) = (&mut f.from, &mut f.to);
            f.lines.retain(|l| {
                let keep = !edge(l, *h) || (seen[&key(l)] < 3 && !key(l).is_empty());
                if !keep && l.y > *h / 2.0 {
                    *from = from.min(l.bottom());
                } else if !keep {
                    *to = to.max(l.top());
                }
                keep
            });
        }
    }
}
