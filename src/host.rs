//! Ce qui diffère entre l'exécutable natif et la version WebAssembly de la page web.

use anyhow::Result;
use std::fs;
use std::io::{Cursor, IsTerminal, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;

pub const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

/// Dossier de travail ; `std::env::temp_dir` n'existe pas en WASI.
pub fn tempdir() -> std::io::Result<TempDir> {
    if cfg!(target_os = "wasi") { tempfile::tempdir_in("/tmp") } else { tempfile::tempdir() }
}

/// Chemin absolu ; WASI ne sait pas résoudre les liens symboliques, et n'en a pas ici.
pub fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    if cfg!(target_os = "wasi") { Ok(Path::new("/").join(path)) } else { path.canonicalize() }
}

/// Décompresse un zip. `ZipArchive::extract` et `tar::Archive::unpack` demandent des fonctions que WASI n'a pas.
pub fn unzip(data: &[u8], dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = PathBuf::from(entry.name()?.into_owned());
        if entry.is_file() {
            save(dir, &name, &mut entry)?;
        }
    }
    Ok(())
}

/// Décompresse un tar : seulement les fichiers ordinaires, donc aucun lien à suivre.
pub fn untar(data: &[u8], dir: &Path) -> Result<()> {
    for entry in tar::Archive::new(data).entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() {
            let name = entry.path()?.into_owned();
            save(dir, &name, &mut entry)?;
        }
    }
    Ok(())
}

/// Vrai si `name`, lu dans un document ou une archive, ne sort pas de son dossier.
pub fn stays_inside(name: &Path) -> bool {
    name.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Écrit un fichier d'archive sous `dir` ; un nom qui en sortirait est ignoré.
fn save(dir: &Path, name: &Path, content: &mut impl Read) -> Result<()> {
    if !stays_inside(name) {
        return Ok(());
    }
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    std::io::copy(&mut content.take(MAX_DOWNLOAD), &mut fs::File::create(path)?)?;
    Ok(())
}

/// Avancement d'une étape longue : une ligne qui se réécrit dans un terminal, des lignes successives pour la page web.
pub struct Progress {
    label: &'static str,
    total: usize,
    done: AtomicUsize,
}

impl Progress {
    pub fn new(label: &'static str, total: usize) -> Self {
        Self { label, total, done: AtomicUsize::new(0) }
    }

    /// Une unité de plus est faite ; affiché cent fois au plus.
    pub fn tick(&self) {
        let done = self.done.fetch_add(1, Ordering::Relaxed) + 1;
        let percent = |n: usize| n * 100 / self.total.max(1);
        if percent(done) == percent(done - 1) {
            return;
        }
        if cfg!(target_os = "wasi") {
            eprintln!("{} {done}/{}", self.label, self.total);
        } else if std::io::stderr().is_terminal() {
            eprint!("\r{} {done}/{}{}", self.label, self.total, if done >= self.total { "\n" } else { "" });
        }
    }
}

/// Fait taire les bibliothèques bavardes tant que la valeur rendue existe ; la page web filtre de son côté.
#[cfg(not(target_os = "wasi"))]
pub fn quiet() -> impl Sized {
    gag::Gag::stderr()
}

#[cfg(target_os = "wasi")]
pub fn quiet() -> impl Sized {}

#[cfg(not(target_os = "wasi"))]
pub fn fetch(url: &str) -> Result<Vec<u8>> {
    use anyhow::{Context, anyhow, bail};
    use std::time::Duration;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent("Mozilla/5.0 (compatible; epub-converter)")
        .build()
        .into();
    let mut last = None;
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(attempt * 2));
        }
        match agent.get(url).call() {
            Ok(mut r) => {
                return r.body_mut().with_config().limit(MAX_DOWNLOAD).read_to_vec().with_context(|| format!("lecture de {url}"));
            }
            Err(ureq::Error::StatusCode(c)) if c < 500 && c != 429 => bail!("{url} : HTTP {c}"),
            Err(e) => last = Some(e),
        }
    }
    Err(anyhow!("{url} : {}", last.unwrap()))
}

/// Le téléchargement est fait par le navigateur, voir `web/src/worker.js`.
#[cfg(target_os = "wasi")]
pub fn fetch(url: &str) -> Result<Vec<u8>> {
    #[link(wasm_import_module = "host")]
    unsafe extern "C" {
        /// Renvoie la taille du contenu, ou l'opposé du code HTTP (-1 : réseau ou CORS).
        fn http_get(url: *const u8, len: usize) -> i32;
        /// Copie le dernier contenu téléchargé.
        fn http_body(into: *mut u8);
    }
    // SAFETY : l'hôte lit `len` octets de `url`, puis écrit exactement la taille qu'il a annoncée.
    unsafe {
        match http_get(url.as_ptr(), url.len()) {
            -1 => anyhow::bail!("{url} : inaccessible depuis le navigateur"),
            n if n < 0 => anyhow::bail!("{url} : HTTP {}", -n),
            n => {
                let mut body = vec![0; n as usize];
                http_body(body.as_mut_ptr());
                Ok(body)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_cannot_escape() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in");
        for name in ["../out.txt", "/out.txt", "a/../../out.txt"] {
            save(&dir, Path::new(name), &mut &b"x"[..]).unwrap();
        }
        save(&dir, Path::new("./a/b.txt"), &mut &b"x"[..]).unwrap();
        assert!(dir.join("a/b.txt").exists() && !d.path().join("out.txt").exists());
    }
}
