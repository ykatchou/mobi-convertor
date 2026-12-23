//! Chargement et adaptation des figures : SVG tramés, images trop grandes réduites.

use crate::host::{self, fetch};
use crate::source::Base;
use anyhow::{Context, Result, anyhow, bail};
use data_url::DataUrl;
use image::{DynamicImage, ImageFormat};
use percent_encoding::percent_decode_str;
use rayon::prelude::*;
use resvg::{tiny_skia, usvg};
use std::io::Cursor;
use std::path::{Component, Path};
use std::sync::LazyLock;

/// Suffisant pour une liseuse 300 dpi, même en paysage.
const MAX_PX: u32 = 1600;

static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
    use usvg::fontdb::Database;
    let mut db = Database::new();
    if cfg!(target_os = "wasi") {
        // Le navigateur ne donne pas accès aux polices installées.
        db.load_font_data(include_bytes!("../web/fonts/STIX2Text-Regular.otf").to_vec());
        db.load_font_data(include_bytes!("../web/fonts/STIX2Text-Bold.otf").to_vec());
        for set in [Database::set_serif_family, Database::set_sans_serif_family, Database::set_monospace_family] {
            set(&mut db, "STIX Two Text");
        }
    } else {
        db.load_system_fonts();
        db.set_serif_family("Georgia");
    }
    usvg::FontdbResolver::new(move || db)
});

pub enum Origin {
    /// Chemin relatif au document.
    Link(String),
    /// Schéma TikZ inclus dans la page.
    Inline(String),
}

pub struct Figure {
    pub origin: Origin,
    /// Nom sans extension dans l'EPUB.
    pub stem: String,
}

pub struct Loaded {
    pub stem: String,
    pub ext: &'static str,
    pub data: Vec<u8>,
}

/// Charge toutes les figures ; les échecs sont renvoyés à part, sans interrompre la conversion.
pub fn load_all(figs: &[Figure], base: &Base, gray: bool) -> (Vec<Loaded>, Vec<(String, String)>) {
    let progress = host::Progress::new("Figures", figs.len());
    let one = |f: &Figure| {
        let loaded = load(f, base, gray).map_err(|e| (f.stem.clone(), format!("{e:#}")));
        progress.tick();
        loaded
    };
    // Quatre à la fois au plus, pour ménager le serveur ; sans fils (WebAssembly), l'une après l'autre.
    let results: Vec<_> = match rayon::ThreadPoolBuilder::new().num_threads(4).build() {
        Ok(pool) => pool.install(|| figs.par_iter().map(one).collect()),
        Err(_) => figs.iter().map(one).collect(),
    };
    let (mut ok, mut ko) = (vec![], vec![]);
    for r in results {
        match r {
            Ok(l) => ok.push(l),
            Err(e) => ko.push(e),
        }
    }
    (ok, ko)
}

fn load(f: &Figure, base: &Base, gray: bool) -> Result<Loaded> {
    let data = match &f.origin {
        Origin::Inline(svg) => svg.clone().into_bytes(),
        Origin::Link(l) => read_link(l, base).with_context(|| format!("figure {l}"))?,
    };
    let (ext, data) = adapt(data, gray)?;
    Ok(Loaded { stem: f.stem.clone(), ext, data })
}

fn read_link(link: &str, base: &Base) -> Result<Vec<u8>> {
    if link.starts_with("data:") {
        let url = DataUrl::process(link).map_err(|e| anyhow!("URL data: invalide ({e:?})"))?;
        return Ok(url.decode_to_vec().map_err(|e| anyhow!("URL data: invalide ({e:?})"))?.0);
    }
    match base {
        Base::Url(u) => fetch(u.join(link)?.as_str()),
        Base::Dir(dir, _) => {
            if link.starts_with("http://") || link.starts_with("https://") {
                return fetch(link);
            }
            let path = percent_decode_str(link.split(['?', '#']).next().unwrap()).decode_utf8()?;
            // Un HTML téléchargé ne doit pas pouvoir embarquer des fichiers hors de son dossier.
            if Path::new(&*path).components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
                bail!("chemin hors du dossier du document");
            }
            Ok(std::fs::read(dir.join(&*path))?)
        }
    }
}

fn adapt(data: Vec<u8>, gray: bool) -> Result<(&'static str, Vec<u8>)> {
    let Ok(format) = image::guess_format(&data) else {
        let head = String::from_utf8_lossy(&data[..data.len().min(2000)]).into_owned();
        if head.contains("<svg") {
            return Ok(("png", encode(DynamicImage::ImageRgb8(raster(&data, MAX_PX)?), ImageFormat::Png, gray)?));
        }
        if data.starts_with(b"%PDF") {
            return Ok(("png", encode(DynamicImage::ImageRgb8(raster_pdf(data)?), ImageFormat::Png, gray)?));
        }
        if data.starts_with(b"%!PS") || data.starts_with(&[0xc5, 0xd0, 0xd3, 0xc6]) {
            bail!("les figures PostScript (EPS) ne sont pas prises en charge");
        }
        bail!("format d'image non reconnu");
    };
    let img = image::load_from_memory(&data)?;
    let big = img.width() > MAX_PX || img.height() > MAX_PX;
    let native = matches!(format, ImageFormat::Png | ImageFormat::Jpeg);
    let out = if format == ImageFormat::Jpeg { ImageFormat::Jpeg } else { ImageFormat::Png };
    let ext = if out == ImageFormat::Jpeg { "jpg" } else { "png" };
    if native && !big && !gray {
        return Ok((ext, data));
    }
    let img = if big { img.resize(MAX_PX, MAX_PX, image::imageops::FilterType::Lanczos3) } else { img };
    Ok((ext, encode(img, out, gray)?))
}

fn encode(img: DynamicImage, format: ImageFormat, gray: bool) -> Result<Vec<u8>> {
    let img = match (gray, img.color().has_alpha()) {
        (true, true) => DynamicImage::ImageLumaA8(img.to_luma_alpha8()),
        (true, false) => DynamicImage::ImageLuma8(img.to_luma8()),
        _ if format == ImageFormat::Jpeg => DynamicImage::ImageRgb8(img.to_rgb8()),
        _ => img,
    };
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format)?;
    Ok(out.into_inner())
}

/// Trame un SVG sur fond blanc, à `target` pixels sur son plus grand côté.
pub fn raster(svg: &[u8], target: u32) -> Result<image::RgbImage> {
    let opts = usvg::Options { font_family: "Georgia".into(), ..Default::default() };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            // Un SVG venu du web ne doit pas pouvoir inclure des fichiers locaux.
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
        font: &*FONTS,
    };
    let tree = usvg::Tree::from_data(svg, &opts, &resolvers).context("SVG illisible")?;
    let size = tree.size();
    let k = target as f32 / size.width().max(size.height());
    let (w, h) = ((size.width() * k).ceil().max(1.0) as u32, (size.height() * k).ceil().max(1.0) as u32);
    let mut pix = tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow!("dimensions de SVG invalides"))?;
    pix.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pix.as_mut());
    let rgb = pix.data().chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| anyhow!("tampon d'image invalide"))
}

/// Première page d'une figure PDF, sur fond blanc.
fn raster_pdf(data: Vec<u8>) -> Result<image::RgbImage> {
    use hayro::hayro_syntax::Pdf;
    let pdf = Pdf::new(data).map_err(|e| anyhow!("PDF illisible ({e:?})"))?;
    let page = pdf.pages().first().ok_or_else(|| anyhow!("PDF sans page"))?;
    let (w, h) = page.render_dimensions();
    render_page(page, MAX_PX as f32 / w.max(h).max(1.0))
}

/// Dessine une page de PDF à `k` pixels par point.
pub fn render_page(page: &hayro::hayro_syntax::page::Page, k: f32) -> Result<image::RgbImage> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::vello_cpu::color::palette::css::WHITE;
    let size = hayro::PixmapSettings { x_scale: k, y_scale: k, bg_color: WHITE };
    let pix = hayro::render(page, &hayro::RenderCache::new(), &InterpreterSettings::default(), &Default::default(), &size);
    let rgb = pix.data_as_u8_slice().chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    image::RgbImage::from_raw(pix.width().into(), pix.height().into(), rgb).ok_or_else(|| anyhow!("tampon d'image invalide"))
}

/// Couverture sobre, pour retrouver l'article dans la bibliothèque de la liseuse.
pub fn cover(title: &str, authors: &[String], note: &str) -> Result<Vec<u8>> {
    let (max, size) = match title.chars().count() {
        0..=45 => (15, 104),
        46..=100 => (20, 80),
        _ => (27, 60),
    };
    let esc = |s: &str| html_escape::encode_text(s).into_owned();
    let mut body = String::new();
    let mut y = 330;
    for l in textwrap::wrap(title, max).into_iter().take(12) {
        body += &format!(r#"<text x="100" y="{y}" font-size="{size}" font-weight="bold">{}</text>"#, esc(&l));
        y += size * 5 / 4;
    }
    y += 50;
    let who = match authors {
        [a, _, _, _, _, ..] => format!("{a} et al."),
        _ => authors.join(", "),
    };
    for l in textwrap::wrap(&who, 40).into_iter().take(4) {
        body += &format!(r#"<text x="100" y="{y}" font-size="44">{}</text>"#, esc(&l));
        y += 60;
    }
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="1600"><rect width="1200" height="1600" fill="#fff"/><rect width="1200" height="150" fill="#222"/><g font-family="Georgia, serif" fill="#111">{body}<text x="100" y="1500" font-size="40">{}</text></g></svg>"##,
        esc(note)
    );
    encode(DynamicImage::ImageRgb8(raster(svg.as_bytes(), 1600)?), ImageFormat::Jpeg, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_html_cannot_read_outside_its_folder() {
        let d = tempfile::tempdir().unwrap();
        let base = Base::Dir(d.path().into(), None);
        assert!(read_link("../secret.png", &base).is_err());
        assert!(read_link("/etc/hosts", &base).is_err());
        assert!(read_link("%2e%2e/secret.png", &base).is_err());
    }

    #[test]
    fn svg_becomes_png() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;
        let (ext, data) = adapt(svg.to_vec(), true).unwrap();
        let img = image::load_from_memory(&data).unwrap();
        assert_eq!((ext, img.width(), img.height()), ("png", 1600, 800));
    }

    #[test]
    fn decodes_base64_data_urls() {
        let base = Base::Dir(".".into(), None);
        assert_eq!(read_link("data:image/png;base64,aGVsbG8=", &base).unwrap(), b"hello");
    }
}
