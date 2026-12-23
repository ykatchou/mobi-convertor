//! EPUB -> MOBI pour Kindle, avec `kindling` : les deux moutures (KF8 et ancien format) dans le même fichier.

use crate::host;
use anyhow::{Context, Result, anyhow};

pub fn from_epub(epub: &[u8]) -> Result<Vec<u8>> {
    let dir = host::tempdir()?;
    host::unzip(epub, dir.path())?;
    let opf = dir.path().join("OEBPS/content.opf");
    let out = dir.path().join("livre.mobi");
    let (no_compress, headwords_only, include_cmet, no_hd_images, creator_tag) = (false, false, false, false, false);
    let (kf8_only, kindle_limits, self_check, kindlegen_parity) = (false, true, true, false);
    let (strict_accents, fold_accents, force_user_fonts) = (false, false, false);
    let _quiet = host::quiet();
    kindling::mobi::build_mobi(
        &opf, &out, no_compress, headwords_only, None, include_cmet, no_hd_images, creator_tag, kf8_only, None,
        kindle_limits, self_check, kindlegen_parity, strict_accents, fold_accents, force_user_fonts,
    )
    .map_err(|e| anyhow!("création du MOBI : {e}"))?;
    std::fs::read(&out).context("lecture du MOBI")
}
