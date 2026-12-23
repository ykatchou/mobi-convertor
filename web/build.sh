#!/usr/bin/env bash
# Construit la page web statique dans web/dist.
# Prérequis : rustup, elm, cmake, curl, git, python3. Le reste est téléchargé dans target/web.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
rustup target add wasm32-wasip1
work=$root/target/web
dist=$root/web/dist
mkdir -p "$work" "$dist"

ENGINE_REV=134f9007fed9376efa3c5ba76ca142a4cc9a0f7c
LIBXML_CRATE=0.3.28
KINDLING_CRATE=0.46.4

fetch() { # url sha256 destination
  [ -f "$3" ] && return
  echo "Téléchargement de ${1##*/}"
  curl -sSfL "$1" -o "$3.part"
  echo "$2  $3.part" | shasum -a 256 -c - >/dev/null
  mv "$3.part" "$3"
}

# --- Outils C pour WebAssembly -------------------------------------------------
case "$(uname -sm)" in
  "Darwin arm64")  sdk=wasi-sdk-35.0-arm64-macos  sum=257b6c4cf1fa06006418c59e7c53a5ccf7d7020a8f18698ddef5550c17db3109 ;;
  "Darwin x86_64") sdk=wasi-sdk-35.0-x86_64-macos sum=6499bc021cfe4d9130505ea54e3fa2334c994db8839051fb400eefbbe55f3b52 ;;
  "Linux x86_64")  sdk=wasi-sdk-35.0-x86_64-linux sum=92848e3c1e3ba924d88489232ab916af7e7ff143ae9dd5f0e437ee0ba4e88d72 ;;
  "Linux aarch64") sdk=wasi-sdk-35.0-arm64-linux  sum=9f80f1cf1a9fcbcd205a9ac1f0a73b3e979b1f21a91838969429a4fd6401c76d ;;
  *) echo "Système non prévu par ce script : ajouter ici l'archive wasi-sdk correspondante" >&2; exit 1 ;;
esac
SDK=$work/$sdk
if [ ! -d "$SDK" ]; then
  fetch "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-35/$sdk.tar.gz" "$sum" "$work/sdk.tgz"
  tar xzf "$work/sdk.tgz" -C "$work" && rm "$work/sdk.tgz"
fi
sysroot=$SDK/share/wasi-sysroot

prefix=$work/prefix
"$root/packaging/xml-libs.sh" "$work" "$prefix" \
  -DCMAKE_TOOLCHAIN_FILE="$SDK/share/cmake/wasi-sdk-p1.cmake" -DWASI_SDK_PREFIX="$SDK" >"$work/xml-libs.log" 2>&1 ||
  { tail -30 "$work/xml-libs.log" >&2; exit 1; }

# --- Crates adaptées -----------------------------------------------------------
if [ ! -f "$work/engine/.ok" ]; then
  rm -rf "$work/engine"
  git -c advice.detachedHead=false clone -q --filter=blob:none https://github.com/dginev/latexml-oxide "$work/engine"
  git -C "$work/engine" checkout -q "$ENGINE_REV"
  git -C "$work/engine" apply "$root/web/patches/latexml-oxide.patch"
  python3 "$root/web/patches/latexml-oxide.py" "$work/engine/latexml_oxide/Cargo.toml"
  touch "$work/engine/.ok"
fi
if [ ! -f "$work/libxml/.ok" ]; then
  rm -rf "$work/libxml" && mkdir -p "$work/libxml"
  fetch "https://static.crates.io/crates/libxml/libxml-$LIBXML_CRATE.crate" 7204718b82c01bba243ef1f83679a8266a0e907e26d9fcf284c4bcd0e6db13ec "$work/libxml.tgz"
  tar xzf "$work/libxml.tgz" -C "$work/libxml" --strip-components 1
  (cd "$work/libxml" && patch -s -p1 <"$root/web/patches/libxml.patch")
  touch "$work/libxml/.ok"
fi

if [ ! -f "$work/kindling/.ok" ]; then
  rm -rf "$work/kindling" && mkdir -p "$work/kindling"
  fetch "https://static.crates.io/crates/kindling-mobi/kindling-mobi-$KINDLING_CRATE.crate" 7a2d7eb635c8461a09fa40957d256ab6fc1bb94d136c15a87338c12532a2195a "$work/kindling.tgz"
  tar xzf "$work/kindling.tgz" -C "$work/kindling" --strip-components 1
  # Pas de fils d'exécution en WASI : compression en série, quelle que soit la taille du texte.
  sed -i.bak 's/if total_length > PARALLEL_THRESHOLD \&\&/if !cfg!(target_os = "wasi") \&\& total_length > PARALLEL_THRESHOLD \&\&/' "$work/kindling/src/mobi.rs"
  grep -q 'cfg!(target_os = "wasi") && total_length' "$work/kindling/src/mobi.rs"
  touch "$work/kindling/.ok"
fi

# --- Programme -----------------------------------------------------------------
# Copie du projet : les crates adaptées modifieraient sinon son Cargo.lock.
app=$work/app
mkdir -p "$app/web"
# Comparaison par contenu : un fichier inchangé garde sa date, et cargo ne recompile pas pour rien.
rsync -rc --delete "$root/src" "$root/texmf" "$app/"
rsync -rc --delete "$root/web/fonts" "$app/web/"
cp "$root/rust-toolchain.toml" "$app/"
[ -f "$app/Cargo.lock" ] || cp "$root/Cargo.lock" "$app/"
{
  cat "$root/Cargo.toml"
  printf '\n[workspace]\n\n[patch."https://github.com/dginev/latexml-oxide"]\n'
  printf 'latexml = { path = "%s/engine/latexml_oxide" }\n' "$work"
  for c in core package contrib; do printf 'latexml_%s = { path = "%s/engine/latexml_%s" }\n' $c "$work" $c; done
  printf '\n[patch.crates-io]\nlibxml = { path = "%s/libxml" }\nkindling-mobi = { path = "%s/kindling" }\n' "$work" "$work"
} >"$app/Cargo.toml.new"
cmp -s "$app/Cargo.toml.new" "$app/Cargo.toml" || cp "$app/Cargo.toml.new" "$app/Cargo.toml"

export KPATHSEA_NO_LINK=1 KPATHSEA_SKIP_TOOLCHAIN_CHECK=1 PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_LIBDIR_wasm32_wasip1=$prefix/lib/pkgconfig PKG_CONFIG_PATH_wasm32_wasip1=$prefix/lib/pkgconfig
export CC_wasm32_wasip1=$SDK/bin/clang CXX_wasm32_wasip1=$SDK/bin/clang++ AR_wasm32_wasip1=$SDK/bin/llvm-ar
export CFLAGS_wasm32_wasip1="--sysroot=$sysroot" CXXFLAGS_wasm32_wasip1="--sysroot=$sysroot"
export BINDGEN_EXTRA_CLANG_ARGS_wasm32_wasip1="--sysroot=$sysroot --target=wasm32-wasip1 -fvisibility=default"
# Le moteur LaTeX est très récursif : 64 Mio de pile.
export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-L native=$prefix/lib -C link-arg=-zstack-size=67108864"
(cd "$app" && CARGO_TARGET_DIR="$work/rust" cargo build --profile web --target wasm32-wasip1)

# --- Page ----------------------------------------------------------------------
gzip -9 -c "$work/rust/wasm32-wasip1/web/latex-to-epub.wasm" >"$dist/converter.bin"
rm -rf "$dist/fonts" # les polices STIX sont dans le programme
cp "$root"/web/src/{index.html,favicon.svg,style.css,main.js,worker.js,converter.js} "$dist/"
mkdir -p "$dist/vendor" "$dist/fonts"
cp -R "$root/web/vendor/browser_wasi_shim" "$dist/vendor/"
cp "$root"/web/src/fonts/* "$dist/fonts/"
cp "$root/web/fonts/OFL.txt" "$dist/fonts/STIX-OFL.txt" # embarquées dans le programme
(cd "$root/web" && elm make src/Main.elm --optimize --output="$dist/elm.js")
cp "$root/LICENSE" "$dist/LICENSE.txt"
python3 "$root/packaging/notices.py" wasm32-wasip1 >"$dist/THIRD-PARTY.txt"
# Licences des paquets Elm, aux versions de elm.json.
sed -nE 's|.*"(elm/[a-z-]+)": "([0-9.]+)".*|\1/\2|p' "$root/web/elm.json" | while read -r package; do
  for f in "${ELM_HOME:-$HOME/.elm}"/*/packages/"$package"/LICENSE; do
    printf '\n%s\n\n' "=== $package ===" && cat "$f"
    break
  done
done >>"$dist/THIRD-PARTY.txt"
echo "Prêt : $dist ($(du -sh "$dist" | cut -f1))"
