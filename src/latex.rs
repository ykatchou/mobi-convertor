//! Conversion LaTeX -> HTML par le moteur d'arXiv (latexml-oxide), embarqué : aucun TeX à installer.

use crate::host;
use anyhow::{Context, Result, anyhow};
use html_escape::{decode_html_entities, encode_double_quoted_attribute as attr};
use include_dir::{Dir, include_dir};
use latexml::{converter::Converter, post};
use latexml_core::common::{Config, OutputFormat};
use latexml_core::util::pathname::{InputConfinement, confine};
use regex::{Captures, Regex};
use std::path::Path;
use std::rc::Rc;

/// Fichiers de packages dont le moteur a besoin et qu'il chercherait sinon dans TeX Live.
static TEXMF: Dir = include_dir!("$CARGO_MANIFEST_DIR/texmf");

/// Garde-fou contre les documents qui bouclent.
#[cfg(not(target_os = "wasi"))]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
/// Le moteur est très récursif.
#[cfg(not(target_os = "wasi"))]
const STACK: usize = 256 << 20;

struct Converted {
    html: String,
    status: String,
    fatal: bool,
}

pub fn to_html(tex: &Path) -> Result<String> {
    let texmf = host::tempdir()?;
    TEXMF.extract(texmf.path()).context("extraction des packages LaTeX embarqués")?;
    let source = tex.to_string_lossy().into_owned();
    let dir = tex.parent().unwrap_or(Path::new(".")).to_string_lossy().into_owned();
    let styles = host::absolute(texmf.path())?.to_string_lossy().into_owned();

    let done = launch(source, dir, styles)?;
    let missing = undefined(&done.status);
    if !missing.is_empty() {
        eprintln!("Avertissement : commandes LaTeX inconnues, ignorées : {}", missing.join(", "));
        if missing.iter().any(|m| m == "{tikzpicture}") {
            eprintln!("  Les schémas TikZ manqueront. Pour un article arXiv, la version HTML les contient.");
        }
    }
    if done.fatal {
        eprintln!("Avertissement : la conversion LaTeX s'est interrompue, le livre est sans doute incomplet");
    }
    Ok(done.html)
}

/// Pas de fils en WebAssembly ; la page peut interrompre une conversion sans fin.
#[cfg(target_os = "wasi")]
fn launch(source: String, dir: String, styles: String) -> Result<Converted> {
    run(source, dir, styles).map_err(|e| anyhow!("conversion LaTeX impossible :\n{}", tail(&e)))
}

#[cfg(not(target_os = "wasi"))]
fn launch(source: String, dir: String, styles: String) -> Result<Converted> {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().stack_size(STACK).spawn(move || {
        let _ = tx.send(run(source, dir, styles));
    })?;
    match rx.recv_timeout(TIMEOUT) {
        Ok(r) => r.map_err(|e| anyhow!("conversion LaTeX impossible :\n{}", tail(&e))),
        Err(mpsc::RecvTimeoutError::Timeout) => anyhow::bail!("la conversion LaTeX dépasse {} minutes", TIMEOUT.as_secs() / 60),
        Err(mpsc::RecvTimeoutError::Disconnected) => anyhow::bail!("le moteur LaTeX s'est arrêté de façon inattendue"),
    }
}

/// À exécuter sur son propre fil : l'état du moteur est local au fil.
fn run(source: String, dir: String, styles: String) -> Result<Converted, String> {
    let paths = vec![dir.clone(), styles.clone()];
    // Un article téléchargé ne doit pas pouvoir lire de fichiers hors de son dossier.
    let _guard = confine(InputConfinement { source: Some(dir.clone()), paths: vec![styles.clone()], ..Default::default() });
    // Ses messages s'adressent aux utilisateurs de LaTeXML ; l'essentiel est repris par `to_html`.
    let _quiet = host::quiet();
    let config = Config {
        verbosity: -1,
        format: OutputFormat::HTML5,
        bindings_dispatch: Some(Rc::new(latexml_package::dispatch)),
        extra_bindings_dispatch: Some(Rc::new(latexml_contrib::dispatch)),
        include_styles: Some(true),
        search_paths: Some(paths.clone()),
        if_limit: Some(latexml_core::common::RUNAWAY_IF_LIMIT),
        absorb_limit: Some(latexml_core::common::RUNAWAY_ABSORB_LIMIT),
        ..Config::default()
    };
    let mut converter = Converter::from_config(config.clone());
    converter.note_main_source(&source);
    converter.prepare_session(&config).map_err(|e| e.to_string())?;
    let core = converter.convert(source);
    let xml = core.result.ok_or_else(|| core.log.clone())?;
    // Rien n'y est écrit, mais sans destination les renvois internes perdent leur lien.
    let destination = format!("{styles}/article.html");
    let out = post::run_post_processing_logged(
        &link_graphics(&xml),
        &post::PostOptions {
            pmml: true,
            stylesheet: post::default_stylesheet(Some("html5")),
            is_html: Some(true),
            default_resources: false,
            // Les figures sont dessinées par notre propre module.
            graphicimages: false,
            destination: Some(&destination),
            source_directory: Some(&dir),
            search_paths: &paths,
            nocache: true,
            ..Default::default()
        },
    );
    if out.html.is_empty() {
        return Err(out.log);
    }
    Ok(Converted { html: out.html, fatal: core.status_code >= 3, status: core.status })
}

/// Fait pointer chaque figure vers son fichier source, que la feuille de style reporte dans `src`.
fn link_graphics(xml: &str) -> String {
    let tag = Regex::new(r"<graphics\b[^>]*>").unwrap();
    let get = |t: &str, name: &str| {
        let re = Regex::new(&format!(r#"\s{name}="([^"]*)""#)).unwrap();
        re.captures(t).map(|c| decode_html_entities(&c[1]).into_owned())
    };
    tag.replace_all(xml, |c: &Captures| {
        let t = &c[0];
        let files = get(t, "candidates").unwrap_or_default();
        // Même figure en plusieurs formats : on prend celui qu'on sait dessiner.
        let known = |f: &&str| [".png", ".jpg", ".jpeg", ".pdf", ".svg", ".gif"].iter().any(|e| f.to_ascii_lowercase().ends_with(e));
        let best = files.split(',').find(known).or_else(|| files.split(',').find(|f| !f.is_empty()));
        match best.map(str::to_string).or_else(|| get(t, "graphic")) {
            Some(f) if get(t, "imagesrc").is_none() => t.replacen("<graphics", &format!("<graphics imagesrc=\"{}\"", attr(&f)), 1),
            _ => t.to_string(),
        }
    })
    .into_owned()
}

/// Le bilan du moteur ressemble à « 2 errors; 2 undefined macros[\foo, {bar}] ».
fn undefined(status: &str) -> Vec<String> {
    let re = Regex::new(r"undefined macros?\[([^\]]*)\]").unwrap();
    re.captures(status).map(|c| c[1].split(", ").map(str::to_string).collect()).unwrap_or_default()
}

fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().collect();
    lines[lines.len().saturating_sub(15)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_undefined_macros_from_status() {
        assert_eq!(undefined(r"3 warnings; 2 undefined macros[\foo, {bar}]"), [r"\foo", "{bar}"]);
        assert!(undefined("No obvious problems").is_empty());
    }

    #[test]
    fn figures_point_to_a_drawable_file() {
        let x = link_graphics(r#"<graphics candidates="fig/a.eps,fig/a.pdf" graphic="fig/a" xml:id="g"/>"#);
        assert!(x.contains(r#"imagesrc="fig/a.pdf""#), "{x}");
    }
}
