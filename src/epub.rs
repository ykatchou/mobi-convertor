//! Assemblage du fichier EPUB 3 avec `epub-builder` (table NCX incluse pour les liseuses EPUB 2).

use anyhow::{Result, anyhow};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use epub_builder::{EpubBuilder, EpubContent, EpubVersion, TocElement, ZipLibrary};
use html_escape::encode_text as esc;
use std::io::Write;
use uuid::Uuid;

pub struct Chapter {
    pub file: String,
    pub title: String,
    pub level: u8,
    pub body: String,
    /// Sous-sections, dans l'ordre.
    pub toc: Vec<TocEntry>,
}

pub struct TocEntry {
    pub level: u8,
    pub title: String,
    pub href: String,
}

pub struct Book {
    pub title: String,
    pub authors: Vec<String>,
    pub date: Option<String>,
    pub lang: String,
    /// Sert à dériver un UUID stable : reconvertir un article remplace l'ancien sur la liseuse.
    pub identifier: String,
    pub chapters: Vec<Chapter>,
    /// (chemin, contenu)
    pub files: Vec<(String, Vec<u8>)>,
    pub cover: Option<Vec<u8>>,
}

fn media_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("svg") => "image/svg+xml",
        Some("jpg") => "image/jpeg",
        _ => "image/png",
    }
}

fn page(lang: &str, title: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head><meta charset=\"utf-8\"/><title>{}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"stylesheet.css\"/></head>\n<body>\n{body}\n</body>\n</html>\n",
        esc(title)
    )
}

pub fn write<W: Write>(book: &Book, out: W) -> Result<()> {
    let err = |e: epub_builder::Error| anyhow!("création de l'EPUB : {e}");
    let mut b = EpubBuilder::new(ZipLibrary::new().map_err(err)?).map_err(err)?;
    b.epub_version(EpubVersion::V30);
    b.set_title(&book.title);
    b.set_authors(book.authors.clone());
    b.set_languages(vec![book.lang.clone()]);
    b.set_toc_name(if book.lang.starts_with("fr") { "Sommaire" } else { "Contents" });
    b.set_generator("latex-to-epub");
    b.set_uuid(Uuid::new_v5(&Uuid::NAMESPACE_URL, book.identifier.as_bytes()));
    if let Some(d) = book.date.as_deref().and_then(|d| d.parse::<NaiveDate>().ok()) {
        b.set_publication_date(DateTime::<Utc>::from_naive_utc_and_offset(d.and_time(NaiveTime::MIN), Utc));
    }
    b.stylesheet(include_bytes!("style.css").as_slice()).map_err(err)?;
    if let Some(c) = &book.cover {
        b.add_cover_image("cover.jpg", c.as_slice(), "image/jpeg").map_err(err)?;
    }
    for c in &book.chapters {
        let xhtml = page(&book.lang, &c.title, &c.body);
        let mut content = EpubContent::new(&c.file, xhtml.as_bytes()).title(&c.title).level(c.level.into());
        // `add` imbrique selon le niveau, contrairement à `child`.
        let mut tree = TocElement::new(&c.file, &c.title).level(c.level.into());
        for t in &c.toc {
            tree.add(TocElement::new(&t.href, &t.title).level(t.level.into()));
        }
        for t in tree.children {
            content = content.child(t);
        }
        b.add_content(content).map_err(err)?;
    }
    for (name, data) in &book.files {
        b.add_resource(name, data.as_slice(), media_type(name)).map_err(err)?;
    }
    b.generate(out).map_err(err)
}
