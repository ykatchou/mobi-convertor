//! Tests de bout en bout, sans réseau.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::Path;
use std::process::{Command, Output};

const PAPER: &str = include_str!("paper.html");

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_latex-to-epub")).args(args).output().unwrap()
}

fn write_paper(dir: &Path) -> String {
    std::fs::write(dir.join("plot.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#).unwrap();
    let p = dir.join("paper.html");
    std::fs::write(&p, PAPER).unwrap();
    p.to_str().unwrap().into()
}

fn read(epub: &Path) -> HashMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(Cursor::new(std::fs::read(epub).unwrap())).unwrap();
    assert_eq!(z.by_index(0).unwrap().name().unwrap(), "mimetype");
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut v = vec![];
            f.read_to_end(&mut v).unwrap();
            (f.name().unwrap().to_string(), v)
        })
        .collect()
}

/// XML bien formé, identifiants uniques, et toute cible de lien ou d'image présente.
fn check(files: &HashMap<String, Vec<u8>>) -> String {
    let mut ids: HashMap<&str, HashSet<String>> = HashMap::new();
    let mut links = vec![];
    let mut all = String::new();
    for (name, data) in files.iter().filter(|(n, _)| n.ends_with(".xhtml") || n.ends_with(".opf") || n.ends_with(".ncx")) {
        let text = std::str::from_utf8(data).unwrap();
        let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        let doc = roxmltree::Document::parse_with_options(text, opts).unwrap_or_else(|e| panic!("{name} : {e}"));
        let set = ids.entry(name).or_default();
        for n in doc.descendants().filter(|n| n.is_element()) {
            if let Some(i) = n.attribute("id") {
                assert!(set.insert(i.into()), "{name} : id {i} dupliqué");
            }
            for a in ["href", "src"] {
                if let Some(v) = n.attribute(a).filter(|v| !v.starts_with("http")) {
                    links.push((name.as_str(), v.to_string()));
                }
            }
        }
        if name.ends_with(".xhtml") && !name.ends_with("nav.xhtml") {
            all.push_str(text);
        }
    }
    for (from, to) in links {
        let (file, frag) = to.split_once('#').unwrap_or((&to, ""));
        let target = if file.is_empty() { from.to_string() } else { format!("OEBPS/{file}") };
        assert!(files.contains_key(&target), "{from} -> {to}");
        assert!(frag.is_empty() || ids[target.as_str()].contains(frag), "{from} -> {to}");
    }
    all
}

#[test]
fn converts_local_html_in_every_math_mode() {
    let d = tempfile::tempdir().unwrap();
    let html = write_paper(d.path());
    for mode in ["png", "svg", "mathml"] {
        let out = d.path().join(format!("{mode}.epub"));
        let r = run(&[&html, "--math", mode, "-o", out.to_str().unwrap()]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let files = read(&out);
        let text = check(&files);
        assert!(files.contains_key("OEBPS/img/f0.png"));
        assert!(text.contains("<b>Theorem 1.</b>"), "{text}");
        assert!(text.contains("<span class=\"eqno\">(1)</span>"));
        assert!(text.contains("epub:type=\"footnote\""));
        assert!(!text.contains("Cited by"));
        let opf = String::from_utf8_lossy(&files["OEBPS/content.opf"]).into_owned();
        assert!(opf.contains("A Small Paper") && opf.contains("Ada Lovelace") && opf.contains("Alan Turing"), "{opf}");
        assert_eq!(text.contains("<math "), mode == "mathml");
    }
}

#[test]
fn missing_figure_is_reported_but_not_fatal() {
    let d = tempfile::tempdir().unwrap();
    let html = write_paper(d.path());
    std::fs::remove_file(d.path().join("plot.svg")).unwrap();
    let out = d.path().join("o.epub");
    let r = run(&[&html, "-o", out.to_str().unwrap()]);
    assert!(r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("plot.svg"));
    assert!(check(&read(&out)).contains("[figure indisponible]"));
}

/// PDF minimal d'une page contenant un rectangle noir.
fn tiny_pdf() -> Vec<u8> {
    pdf("0 0 0 rg 20 20 60 30 re f", "200 100")
}

fn pdf(stream: &str, size: &str) -> Vec<u8> {
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 SIZE]/Contents 4 0 R/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>/F2<</Type/Font/Subtype/Type1/BaseFont/Times-Bold>>>>>>>>".replace("SIZE", size),
        format!("<</Length {}>>stream\n{stream}\nendstream", stream.len()),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = vec![];
    for (i, o) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let xref = pdf.len();
    pdf += "xref\n0 5\n0000000000 65535 f \n";
    offsets.iter().for_each(|o| pdf += &format!("{o:010} 00000 n \n"));
    pdf += &format!("trailer<</Size 5/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF");
    pdf.into_bytes()
}

fn archive(path: &Path, files: &[(&str, &[u8])]) {
    let file = std::fs::File::create(path).unwrap();
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, Default::default()));
    for (name, body) in files {
        let mut h = tar::Header::new_ustar();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        tar.append_data(&mut h, name, *body).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
}

/// Archive arXiv complète, avec le moteur LaTeX embarqué et aucun TeX visible.
#[test]
fn converts_latex_archive_without_tex() {
    let d = tempfile::tempdir().unwrap();
    let tgz = d.path().join("src.tar.gz");
    archive(
        &tgz,
        &[
            ("main.tex", include_bytes!("latex/main.tex")),
            ("body.tex", include_bytes!("latex/body.tex")),
            ("refs.bib", include_bytes!("latex/refs.bib")),
            ("fig/plot.pdf", &tiny_pdf()),
        ],
    );
    let out = d.path().join("o.epub");
    let r = Command::new(env!("CARGO_BIN_EXE_latex-to-epub"))
        .args([tgz.to_str().unwrap(), "-o", out.to_str().unwrap()])
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success(), "{log}");
    assert!(!log.contains("Avertissement"), "{log}");
    let files = read(&out);
    let text = check(&files);
    for expected in ["Grace Hopper", "Theorem 1", "Algorithm 1", "Knuth", "class=\"eqno\">(1)<", "<b>while</b>", "A tiny plot"] {
        assert!(text.contains(expected), "« {expected} » absent :\n{text}");
    }
    for target in ["#S1", "#S1.E1", "#bib.bib1"] {
        assert!(text.contains(&format!("{target}\"")), "lien vers {target} absent :\n{text}");
    }
    let png = image::load_from_memory(&files["OEBPS/img/f0.png"]).unwrap().to_luma8();
    assert_eq!(png.dimensions(), (1600, 800));
    assert!(png.get_pixel(400, 500).0[0] < 50 && png.get_pixel(1400, 100).0[0] > 200);
}

/// Un article téléchargé ne doit pas pouvoir recopier un fichier de l'utilisateur.
#[test]
fn latex_cannot_read_outside_its_folder() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("secret.tex"), "TOPSECRET").unwrap();
    std::fs::create_dir(d.path().join("src")).unwrap();
    let tex = d.path().join("src/a.tex");
    let abs = d.path().join("secret.tex");
    let body = format!("\\documentclass{{article}}\\begin{{document}}Visible. \\input{{../secret}} \\input{{{}}}\\end{{document}}", abs.display());
    std::fs::write(&tex, body).unwrap();
    let out = d.path().join("o.epub");
    let r = run(&[tex.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let text = check(&read(&out));
    assert!(text.contains("Visible") && !text.contains("TOPSECRET"), "{text}");
}

#[test]
fn unknown_latex_commands_are_reported() {
    let d = tempfile::tempdir().unwrap();
    let tex = d.path().join("a.tex");
    std::fs::write(&tex, "\\documentclass{article}\\begin{document}Hello \\nosuchthing world\\end{document}").unwrap();
    let r = run(&[tex.to_str().unwrap(), "-o", d.path().join("o.epub").to_str().unwrap()]);
    let log = String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success() && log.contains("nosuchthing"), "{log}");
}

/// Le texte est recoulé, le dessin devient une image à sa place.
#[test]
fn pdf_is_reflowed() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.pdf");
    let mut page = String::from("BT /F2 18 Tf 72 720 Td (A Study of Reflow) Tj ET BT /F2 13 Tf 72 680 Td (1 Introduction) Tj ET ");
    let before = [
        "The first paragraph of this page is long enough to fill the whole line, so that",
        "the reader recognises running text and joins the lines, including a hyphen-",
        "ated word, before the drawing.",
    ];
    let after = [
        "The second paragraph comes after the drawing and is again long enough to be seen",
        "as running text by the program.",
    ];
    let mut line = |t: &str, y: i32| page += &format!("BT /F1 11 Tf 72 {y} Td ({t}) Tj ET ");
    before.iter().enumerate().for_each(|(i, t)| line(t, 655 - 13 * i as i32));
    after.iter().enumerate().for_each(|(i, t)| line(t, 480 - 13 * i as i32));
    page += "0 0 0 rg 200 520 150 80 re f";
    std::fs::write(&path, pdf(&page, "612 792")).unwrap();
    let out = d.path().join("o.epub");
    let r = run(&[path.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let files = read(&out);
    let text = check(&files);
    assert!(text.contains("joins the lines, including a hyphenated word, before the drawing."), "{text}");
    assert!(text.contains("A Study of Reflow") && text.contains("1 Introduction</h1>"), "{text}");
    let (a, b, c) = (text.find("before the drawing.").unwrap(), text.find("img/f0.png").unwrap(), text.find("The second paragraph").unwrap());
    assert!(a < b && b < c, "{text}");
    assert_eq!(files.keys().filter(|f| f.contains("img/")).count(), 1);
}

#[test]
fn scanned_pdf_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.pdf");
    std::fs::write(&path, tiny_pdf()).unwrap();
    let r = run(&[path.to_str().unwrap(), "-o", d.path().join("o.epub").to_str().unwrap()]);
    assert!(!r.status.success() && String::from_utf8_lossy(&r.stderr).contains("numérisées"));
}

#[test]
fn tables_can_be_drawn_as_images() {
    let d = tempfile::tempdir().unwrap();
    let (paper, out) = (write_paper(d.path()), d.path().join("t.epub"));
    let r = run(&[&paper, "--table-images", "-o", out.to_str().unwrap()]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let files = read(&out);
    let text = check(&files);
    assert!(!text.contains("<table") && text.contains("src=\"img/t0.png\""));
    // Aucune formule inutile : celles des tableaux sont dans l'image.
    for name in files.keys().filter_map(|n| n.strip_prefix("OEBPS/")).filter(|n| n.starts_with("math/")) {
        assert!(text.contains(name), "{name}");
    }
}
