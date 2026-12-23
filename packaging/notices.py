"""Rassemble les licences de tout ce que contiennent les paquets distribués.

Usage : python3 packaging/notices.py CIBLE_RUST > THIRD-PARTY.txt
"""
import json
import pathlib
import subprocess
import sys
import tarfile

root = pathlib.Path(__file__).resolve().parent.parent
target = sys.argv[1]
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target], cwd=root))
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# Seulement ce qui finit dans le programme : ni les tests, ni les outils de construction.
used, todo = set(), [meta["resolve"]["root"]]
while todo:
    current = todo.pop()
    if current not in used:
        used.add(current)
        todo += [d["pkg"] for d in nodes[current]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
used.discard(meta["resolve"]["root"])
packages = sorted((p for p in meta["packages"] if p["id"] in used), key=lambda p: (p["name"], p["version"]))

print(f"""latex-to-epub is free software, under the GNU GPL version 3 or later (see
LICENSE). Sources: https://github.com/ykatchou/mobi-convertor
It contains the components below, under their own licenses.

Also included: libxml2 and libxslt (MIT), LaTeX packages (LPPL, MIT; see texmf/ in
the sources), KaTeX fonts (OFL).

{"=" * 78}
""")
texts = {}
for p in packages:
    print(f"{p['name']} {p['version']}: {p['license'] or 'see license file'}  {p['repository'] or ''}".rstrip())
    folder = pathlib.Path(p["manifest_path"]).parent
    for f in sorted(folder.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")):
            texts.setdefault(f.read_text(errors="replace").strip(), []).append(p["name"])
    if p["name"] == "libmarpa-asf-sys":
        for archive in folder.glob("*.tar.gz"):
            with tarfile.open(archive) as tar:
                for m in tar:
                    if m.isfile() and pathlib.PurePath(m.name).name.upper().startswith(("COPYING", "LICENSE")):
                        texts.setdefault(tar.extractfile(m).read().decode(errors="replace").strip(), []).append(p["name"])
for text, names in texts.items():
    print(f"\n{'=' * 78}\n{', '.join(sorted(set(names)))}\n{'=' * 78}\n\n{text}")
