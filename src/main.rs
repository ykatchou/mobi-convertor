//! Convertit un article scientifique (arXiv, HTML LaTeXML ou LaTeX) en EPUB pour liseuse.

mod convert;
mod epub;
mod figures;
mod host;
mod latex;
mod math;
mod mobi;
mod pdf;
mod source;
mod tex;

use anyhow::{Context, Result, bail};
use clap::Parser;
use html_escape::{encode_double_quoted_attribute as attr, encode_text as esc};
use math::{MathBank, MathMode};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Convertit un article arXiv, HTML ou LaTeX en EPUB agréable à lire sur liseuse")]
struct Args {
    /// Identifiant arXiv, URL, fichier .html/.tex/.pdf, archive .tar.gz/.zip ou dossier de sources
    input: String,
    /// Fichier produit (par défaut : d'après l'identifiant ou le titre)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Format produit (par défaut : d'après l'extension de `--output`, sinon epub)
    #[arg(short, long, value_enum)]
    format: Option<Format>,
    /// Affichage des formules
    #[arg(long, value_enum, default_value = "png")]
    math: MathMode,
    /// Largeur d'écran visée, en em : plus petit, les équations sont coupées plus tôt
    #[arg(long, default_value_t = 26.0, value_parser = line_width)]
    line_width: f64,
    /// Figures en niveaux de gris (fichier plus léger)
    #[arg(long)]
    grayscale: bool,
    /// Pour arXiv : partir des sources LaTeX plutôt que de la version HTML
    #[arg(long)]
    from_source: bool,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
enum Format {
    /// Toutes les liseuses, et l'envoi par « Send to Kindle »
    Epub,
    /// Kindle, par câble USB
    Mobi,
}

fn line_width(s: &str) -> Result<f64, String> {
    match s.parse() {
        Ok(v) if (10.0..=200.0).contains(&v) => Ok(v),
        _ => Err("attendu : un nombre entre 10 et 200".into()),
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let format = args.format.unwrap_or_else(|| match &args.output {
        Some(p) if p.extension().is_some_and(|e| e == "mobi") => Format::Mobi,
        _ => Format::Epub,
    });
    let doc = source::load(&args.input, args.from_source)?;
    let mut bank = MathBank::new(args.math, args.line_width);
    let mut out = convert::convert(&doc.html, &mut bank);
    if out.chapters.iter().all(|c| c.body.trim().is_empty()) {
        bail!("aucun contenu trouvé dans le document");
    }

    let title = doc.meta.title.clone().unwrap_or(out.title);
    let authors = if doc.meta.authors.is_empty() { out.authors } else { doc.meta.authors.clone() };
    eprintln!("Mise en page de {} figures et des formules", out.figures.len());
    let (figs, failed) = figures::load_all(&out.figures, &doc.base, args.grayscale);
    for (stem, why) in &failed {
        eprintln!("Avertissement : {stem} ignorée, {why}");
    }
    let ext: HashMap<&str, &str> = figs.iter().map(|f| (f.stem.as_str(), f.ext)).collect();
    let img = Regex::new("<img([^>]*) src=\"(img/f\\d+)@\"([^>]*)/>")?;
    for c in &mut out.chapters {
        c.body = img
            .replace_all(&c.body, |m: &Captures| match ext.get(&m[2]) {
                Some(e) => format!("<img{} src=\"{}.{e}\"{}/>", &m[1], &m[2], &m[3]),
                None => "<i>[figure indisponible]</i>".into(),
            })
            .into_owned();
    }

    let id = doc.meta.arxiv_id.as_deref();
    let mut head = format!("<h1>{}</h1>\n", esc(&title));
    if !authors.is_empty() {
        head += &format!("<p class=\"au\">{}</p>\n", esc(&authors.join(", ")));
    }
    let mut src = vec![];
    if let Some(i) = id {
        src.push(format!("<a href=\"https://arxiv.org/abs/{0}\">arXiv:{0}</a>", attr(i)));
    }
    src.extend(doc.meta.date.as_deref().map(|d| esc(d).into_owned()));
    if !src.is_empty() {
        head += &format!("<p class=\"src\">{}</p>\n", src.join(" · "));
    }
    out.chapters[0].body.insert_str(0, &head);

    let note = [id.map(|i| format!("arXiv:{i}")), doc.meta.date.clone()].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
    let cover = figures::cover(&title, &authors, &note)?;
    let mut files = bank.render()?;
    let (n_img, n_fig) = (files.len(), figs.len());
    files.extend(figs.into_iter().map(|f| (format!("{}.{}", f.stem, f.ext), f.data)));

    let path = args.output.unwrap_or_else(|| {
        let ext = if format == Format::Mobi { "mobi" } else { "epub" };
        PathBuf::from(format!("{}.{ext}", slug(id.unwrap_or(&title))))
    });
    let book = epub::Book {
        identifier: id.map_or_else(|| title.clone(), |i| format!("https://arxiv.org/abs/{i}")),
        title,
        authors,
        date: doc.meta.date,
        lang: out.lang,
        chapters: out.chapters,
        files,
        cover: Some(cover),
    };
    let mut data = Vec::new();
    epub::write(&book, &mut data)?;
    if format == Format::Mobi {
        eprintln!("Création du MOBI");
        data = mobi::from_epub(&data)?;
    }
    std::fs::write(&path, &data).with_context(|| format!("écriture de {}", path.display()))?;

    println!("{} ({:.1} Mo)", path.display(), data.len() as f64 / 1e6);
    println!(
        "  {} chapitres, {n_fig} figures, formules : {} en texte, {n_img} images distinctes",
        book.chapters.len(),
        bank.text_count
    );
    if !bank.failures.is_empty() {
        println!("  {} formules non rendues (affichées en texte brut) :", bank.failures.len());
        for f in bank.failures.iter().take(5) {
            println!("    {}", f.chars().take(100).collect::<String>());
        }
    }
    Ok(())
}

fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let s: String = s.chars().take(80).collect();
    if s.is_empty() { "article".into() } else { s }
}
