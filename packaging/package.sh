#!/usr/bin/env bash
# Assemble une archive à distribuer : programme, mode d'emploi et licences.
# Usage : package.sh CIBLE_RUST   (après `cargo build --release --target CIBLE_RUST`)
set -euo pipefail
cd "$(dirname "$0")/.."
name=latex-to-epub-$1
out=target/packages/$name
rm -rf "$out" && mkdir -p "$out"
cp "target/$1/release/latex-to-epub" README.md LICENSE "$out/"
python3 packaging/notices.py "$1" >"$out/THIRD-PARTY.txt"
tar czf "$out.tar.gz" -C target/packages "$name"
ls -lh "$out.tar.gz"
