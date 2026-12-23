#!/usr/bin/env bash
# Compile libxml2 et libxslt en bibliothèques statiques.
# Usage : xml-libs.sh DOSSIER_DE_TRAVAIL PRÉFIXE [options cmake...]
set -euo pipefail
work=$1 prefix=$2
shift 2
[ -f "$prefix/lib/libxslt.a" ] && exit
mkdir -p "$work"

get() { # url sha256
  local file=$work/${1##*/}
  curl -sSfL --retry 3 "$1" -o "$file"
  if command -v sha256sum >/dev/null; then echo "$2  $file" | sha256sum -c - >/dev/null
  else echo "$2  $file" | shasum -a 256 -c - >/dev/null; fi
  tar xJf "$file" -C "$work"
}
get https://download.gnome.org/sources/libxml2/2.13/libxml2-2.13.9.tar.xz a2c9ae7b770da34860050c309f903221c67830c86e4a7e760692b803df95143a
get https://download.gnome.org/sources/libxslt/1.1/libxslt-1.1.43.tar.xz 5a3d6b383ca5afc235b171118e90f5ff6aa27e9fea3303065231a6d403f0183a

common=(-DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$prefix"
  -DCMAKE_FIND_ROOT_PATH="$prefix" -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DBUILD_SHARED_LIBS=OFF "$@")
cmake -S "$work/libxml2-2.13.9" -B "$work/bx" "${common[@]}" -DLIBXML2_WITH_{THREADS,PYTHON,PROGRAMS,TESTS,ICONV,LZMA,ZLIB,HTTP,MODULES}=OFF
cmake --build "$work/bx" -j4 --target install
cmake -S "$work/libxslt-1.1.43" -B "$work/bt" "${common[@]}" -DLIBXSLT_WITH_{PYTHON,PROGRAMS,TESTS,CRYPTO,MODULES,THREADS}=OFF
cmake --build "$work/bt" -j4 --target install
