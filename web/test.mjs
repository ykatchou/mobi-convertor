// Vérifie web/dist sans navigateur : le convertisseur WebAssembly face à du HTML, du LaTeX et un lien.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";

const here = new URL(".", import.meta.url);
const { run } = await import(new URL("dist/converter.js", here));
const sample = (path) => new Uint8Array(readFileSync(new URL(`../tests/${path}`, here)));
const module = await WebAssembly.compile(gunzipSync(readFileSync(new URL("dist/converter.bin", here))));

function convert(input, files, format, get = () => -1) {
  const log = [];
  const bytes = run(module, input, files, format, { get, report: (l) => log.push(l) });
  return { bytes: Buffer.from(bytes), log: log.join("\n") };
}

const html = convert("/in/paper.html", [["paper.html", sample("paper.html")]], "epub");
assert.equal(html.bytes.subarray(0, 2).toString(), "PK");

const mobi = convert("/in/paper.html", [["paper.html", sample("paper.html")]], "mobi");
assert.equal(mobi.bytes.subarray(60, 68).toString(), "BOOKMOBI");

const tex = ["main.tex", "body.tex", "refs.bib"].map((n) => [n, sample(`latex/${n}`)]);
const latex = convert("/in", tex, "epub");
assert.match(latex.log, /Conversion de/);
assert.doesNotMatch(latex.log, /commandes LaTeX inconnues/);

const asked = [];
const link = convert("https://arxiv.org/abs/1234.56789", [], "epub", (url) => (asked.push(url), url.includes("/html/") ? sample("paper.html") : -404));
assert.equal(asked[0], "https://arxiv.org/html/1234.56789");
assert.equal(link.bytes.subarray(0, 2).toString(), "PK");

assert.throws(() => convert("1234.56789", [], "epub", () => -404), { code: "notFound" });
console.log("Page web : tout est bon");
