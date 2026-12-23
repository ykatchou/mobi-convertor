//! Obtention du HTML LaTeXML : arXiv, page web, fichier HTML ou sources LaTeX.

use crate::host::{self, MAX_DOWNLOAD, fetch};
use crate::latex;
use crate::pdf;
use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use url::Url;

/// Emplacement par rapport auquel se résolvent les figures.
pub enum Base {
    Url(Url),
    /// Le répertoire temporaire éventuel vit aussi longtemps que le document.
    Dir(PathBuf, Option<tempfile::TempDir>),
}

#[derive(Default, Debug, Clone)]
pub struct Meta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    /// AAAA-MM-JJ
    pub date: Option<String>,
    pub arxiv_id: Option<String>,
}

pub struct Document {
    pub html: String,
    pub base: Base,
    pub meta: Meta,
}

fn fetch_text(url: &str) -> Result<String> {
    Ok(String::from_utf8_lossy(&fetch(url)?).into_owned())
}

/// Reconnaît `2612.18601v1`, `arXiv:...`, `math.AG/0601001` et les URL arxiv.org/ar5iv.
pub fn arxiv_id(input: &str) -> Option<String> {
    let id = r"(\d{4}\.\d{4,5}|[a-z\-]+(?:\.[A-Z]{2})?/\d{7})(v\d+)?";
    let url = Regex::new(&format!(
        r"^(?:https?://)?(?:www\.|export\.)?(?:arxiv\.org|ar5iv\.org|ar5iv\.labs\.arxiv\.org)/(?:abs|html|pdf|src|e-print|format)/{id}(?:\.pdf)?/?(?:[?#].*)?$"
    ))
    .unwrap();
    let bare = Regex::new(&format!(r"^(?i:arxiv:)?{id}$")).unwrap();
    let c = url.captures(input).or_else(|| bare.captures(input))?;
    Some(format!("{}{}", &c[1], c.get(2).map_or("", |v| v.as_str())))
}

pub fn load(input: &str, from_source: bool) -> Result<Document> {
    let path = Path::new(input);
    if path.exists() {
        return load_path(path);
    }
    if let Some(id) = arxiv_id(input) {
        return load_arxiv(&id, from_source);
    }
    if input.starts_with("http://") || input.starts_with("https://") {
        eprintln!("Téléchargement de {input}");
        return Ok(Document { html: fetch_text(input)?, base: Base::Url(Url::parse(input)?), meta: Meta::default() });
    }
    bail!("« {input} » n'est ni un fichier existant, ni une URL, ni un identifiant arXiv")
}

fn is_paper(html: &str) -> bool {
    html.contains("ltx_document")
}

fn load_arxiv(id: &str, from_source: bool) -> Result<Document> {
    // Un navigateur n'a pas le droit de lire /abs/ ni ar5iv, qui n'autorisent pas les autres sites (CORS).
    let browser = cfg!(target_os = "wasi");
    let unknown = Meta { arxiv_id: Some(id.into()), ..Default::default() };
    let meta = if browser {
        unknown
    } else {
        fetch_text(&format!("https://arxiv.org/abs/{id}")).map(|page| parse_abs(&page, id)).unwrap_or_else(|e| {
            eprintln!("Avertissement : métadonnées arXiv indisponibles ({e})");
            unknown
        })
    };
    if !from_source {
        let mirrors = [format!("https://arxiv.org/html/{id}"), format!("https://ar5iv.labs.arxiv.org/html/{id}")];
        for url in mirrors.into_iter().take(if browser { 1 } else { 2 }) {
            eprintln!("Téléchargement de {url}");
            match fetch_text(&url) {
                Ok(html) if is_paper(&html) => {
                    return Ok(Document { html, base: Base::Url(Url::parse(&url)?), meta });
                }
                Ok(_) => eprintln!("  pas de version HTML à cette adresse"),
                Err(e) => eprintln!("  {e}"),
            }
        }
        eprintln!("Aucune version HTML : conversion depuis les sources LaTeX");
    }
    let url = format!("https://arxiv.org/src/{id}");
    eprintln!("Téléchargement de {url}");
    let from_src = fetch(&url).and_then(|d| from_archive(&d));
    let mut doc = match from_src {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Sources LaTeX inexploitables ({e:#}) : conversion depuis le PDF");
            from_pdf(fetch(&format!("https://arxiv.org/pdf/{id}"))?)?
        }
    };
    doc.meta = meta;
    Ok(doc)
}

/// Certains `.tex` ne font qu'insérer l'article en PDF : c'est lui qu'il faut lire.
fn wrapped_pdf(tex: &str) -> Option<&str> {
    let start = tex.find("\\begin{document}")?;
    let body = &tex[start..];
    if body.contains("\\section") || body.contains("\\input") || body.contains("\\include{") {
        return None;
    }
    let rest = &body[body.find("\\includepdf")? + "\\includepdf".len()..];
    let rest = if rest.starts_with('[') { &rest[rest.find("]{")? + 1..] } else { rest };
    let (name, _) = rest.strip_prefix('{')?.split_once('}')?;
    host::stays_inside(Path::new(name.trim())).then_some(name.trim())
}

fn parse_abs(page: &str, id: &str) -> Meta {
    let doc = scraper::Html::parse_document(page);
    let get = |name: &str| -> Vec<String> {
        let sel = scraper::Selector::parse(&format!("meta[name='{name}']")).unwrap();
        doc.select(&sel).filter_map(|m| m.attr("content")).map(|s| s.trim().to_string()).collect()
    };
    let flip = |a: String| match a.split_once(", ") {
        Some((last, first)) => format!("{first} {last}"),
        None => a,
    };
    Meta {
        title: get("citation_title").into_iter().next(),
        authors: get("citation_author").into_iter().map(flip).collect(),
        date: get("citation_date").into_iter().next().map(|d| d.replace('/', "-")),
        arxiv_id: Some(id.into()),
    }
}

fn load_path(path: &Path) -> Result<Document> {
    if path.is_dir() {
        return from_dir(path);
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" | "xhtml" => Ok(Document {
            html: String::from_utf8_lossy(&fs::read(path)?).into_owned(),
            base: Base::Dir(path.parent().unwrap_or(Path::new("")).to_path_buf(), None),
            meta: Meta::default(),
        }),
        "tex" | "ltx" => from_tex(path),
        _ => from_archive(&fs::read(path)?).with_context(|| format!("lecture de {}", path.display())),
    }
}

/// Dossier ou archive : du LaTeX, sinon une page web enregistrée avec ses images.
fn from_dir(dir: &Path) -> Result<Document> {
    let page = |e: &fs::DirEntry| e.path().extension().is_some_and(|x| x == "html" || x == "htm" || x == "xhtml");
    match (main_tex(dir), fs::read_dir(dir)?.flatten().find(page)) {
        (Err(_), Some(page)) => load_path(&page.path()),
        (tex, _) => from_tex(&tex?),
    }
}

/// Les figures sont incluses dans le HTML produit.
fn from_pdf(data: Vec<u8>) -> Result<Document> {
    Ok(Document { html: pdf::to_html(data)?, base: Base::Dir(PathBuf::new(), None), meta: Meta::default() })
}

/// Archive arXiv : tar.gz, .tex.gz, tar ou zip.
fn from_archive(data: &[u8]) -> Result<Document> {
    if data.starts_with(b"%PDF") {
        return from_pdf(data.to_vec());
    }
    let dir = host::tempdir()?;
    unpack(data, dir.path())?;
    let mut doc = from_dir(dir.path())?;
    // Les figures sont lues dans les sources, une fois le texte converti.
    if let Base::Dir(_, slot @ None) = &mut doc.base {
        *slot = Some(dir);
    }
    Ok(doc)
}

fn unpack(data: &[u8], dir: &Path) -> Result<()> {
    if data.starts_with(b"%PDF") {
        bail!("les auteurs n'ont déposé qu'un PDF : pas de sources LaTeX à convertir");
    }
    if data.starts_with(&[0x1f, 0x8b]) {
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(data).take(4 * MAX_DOWNLOAD).read_to_end(&mut raw)?;
        return unpack(&raw, dir);
    }
    if data.starts_with(b"PK\x03\x04") {
        host::unzip(data, dir)?;
    } else if data.get(257..262) == Some(b"ustar") {
        host::untar(data, dir)?;
    } else if String::from_utf8_lossy(data).contains("\\document") {
        fs::write(dir.join("main.tex"), data)?;
    } else {
        bail!("format non reconnu (attendu : .html, .tex, .tar.gz, .zip ou dossier)");
    }
    Ok(())
}

/// Fichier principal : celui déclaré dans 00README.json, sinon celui qui porte `\documentclass`.
fn main_tex(dir: &Path) -> Result<PathBuf> {
    let readme = fs::read(dir.join("00README.json")).ok().and_then(|r| serde_json::from_slice::<serde_json::Value>(&r).ok());
    let sources = readme.as_ref().and_then(|r| r["sources"].as_array()).into_iter().flatten();
    for name in sources.filter(|s| s["usage"] == "toplevel").filter_map(|s| s["filename"].as_str()) {
        let inside = Path::new(name).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        if inside && (name.ends_with(".tex") || name.ends_with(".ltx")) && dir.join(name).is_file() {
            return Ok(dir.join(name));
        }
    }
    let class = Regex::new(r"(?m)^[^%\n]*\\document(?:class|style)").unwrap();
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)? {
            let e = e?;
            let p = e.path();
            if e.file_type()?.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "tex" || x == "ltx") {
                let txt = String::from_utf8_lossy(&fs::read(&p)?).into_owned();
                if class.is_match(&txt) {
                    let named = ["main", "ms", "paper", "article"].contains(&p.file_stem().unwrap().to_str().unwrap_or(""));
                    // Au plus près de la racine, puis nom usuel, puis le plus gros.
                    found.push((p.components().count(), !named, usize::MAX - txt.len(), p));
                }
            }
        }
    }
    found.sort();
    found.into_iter().next().map(|f| f.3).ok_or_else(|| anyhow!("aucun fichier .tex avec \\documentclass dans {}", dir.display()))
}

fn from_tex(tex: &Path) -> Result<Document> {
    let source = fs::read(tex).with_context(|| format!("lecture de {}", tex.display()))?;
    if let Some(name) = wrapped_pdf(&String::from_utf8_lossy(&source)) {
        let path = tex.with_file_name(name);
        let path = if path.extension().is_some() { path } else { path.with_extension("pdf") };
        if let Ok(data) = fs::read(path) {
            return from_pdf(data);
        }
    }
    let tex = host::absolute(tex)?;
    eprintln!("Conversion de {}", tex.display());
    let html = latex::to_html(&tex)?;
    let dir = tex.parent().unwrap().to_path_buf();
    Ok(Document { html, base: Base::Dir(dir, None), meta: Meta::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_wrapped_pdf() {
        let tex = |body: &str| format!("\\documentclass{{article}}\\begin{{document}}{body}\\end{{document}}");
        assert_eq!(wrapped_pdf(&tex(r"\includepdf[pages=1-last]{main.pdf}")), Some("main.pdf"));
        assert_eq!(wrapped_pdf(&tex(r"\includepdf{main}")), Some("main"));
        assert_eq!(wrapped_pdf(&tex(r"\section{A} \includepdf{annexe}")), None);
        assert_eq!(wrapped_pdf(&tex(r"\includepdf{../secret}")), None);
        assert_eq!(wrapped_pdf(&tex(r"\includepdf{/secret.pdf}")), None);
        assert_eq!(wrapped_pdf(&tex("texte")), None);
    }

    #[test]
    fn recognizes_arxiv_inputs() {
        for s in [
            "2612.18601v1",
            "arXiv:2612.18601v1",
            "https://arxiv.org/abs/2612.18601v1",
            "https://arxiv.org/html/2612.18601v1",
            "https://arxiv.org/src/2612.18601v1",
            "https://arxiv.org/pdf/2612.18601v1.pdf",
        ] {
            assert_eq!(arxiv_id(s).as_deref(), Some("2612.18601v1"), "{s}");
        }
        assert_eq!(arxiv_id("math.AG/0601001").as_deref(), Some("math.AG/0601001"));
        assert_eq!(arxiv_id("https://example.org/abs/2612.18601"), None);
    }

    #[test]
    fn finds_main_file() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.tex"), "% \\documentclass{x}\nchapitre").unwrap();
        fs::write(d.path().join("b.tex"), "\\documentclass{article}").unwrap();
        assert!(main_tex(d.path()).unwrap().ends_with("b.tex"));
        fs::write(d.path().join("00README.json"), r#"{"sources":[{"usage":"toplevel","filename":"a.tex"}]}"#).unwrap();
        assert!(main_tex(d.path()).unwrap().ends_with("a.tex"));
    }

    #[test]
    fn unpacks_single_gzipped_tex_and_rejects_pdf() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(vec![], Default::default());
        gz.write_all(b"\\documentclass{article}").unwrap();
        let d = tempfile::tempdir().unwrap();
        unpack(&gz.finish().unwrap(), d.path()).unwrap();
        assert!(d.path().join("main.tex").is_file());
        assert!(unpack(b"%PDF-1.7", d.path()).is_err());
    }
}
