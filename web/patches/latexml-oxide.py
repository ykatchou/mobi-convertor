"""Rend les dépendances propres aux systèmes natifs optionnelles, pour WebAssembly."""
import re
import sys

path = sys.argv[1]
text = open(path).read()
native = []
for name in ("mimalloc", "libmimalloc-sys", "ctrlc"):
    line = re.search(rf"^{name} = .*\n", text, re.M)[0]
    native.append(line)
    text = text.replace(line, "")
marker = "[target.'cfg(unix)'.dependencies]\n"
text = text.replace(marker, "[target.'cfg(not(target_os = \"wasi\"))'.dependencies]\n" + "".join(native) + "\n" + marker, 1)
open(path, "w").write(text)
