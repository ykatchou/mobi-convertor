// Charge le convertisseur et l'exécute à l'écart de l'interface, qui reste fluide.
import { failure, run } from "./converter.js";

const MIME = { mobi: "application/x-mobipocket-ebook", epub: "application/epub+zip" };
const progress = (step, percent, code, detail = "") =>
  postMessage({ type: "progress", step, percent: Math.round(percent), code, detail: String(detail) });

/** Télécharge puis compile le convertisseur (compressé, quelques dizaines de Mo une fois ouvert). */
async function loadEngine() {
  const response = await fetch("converter.bin");
  if (!response.ok) throw failure("engine");
  const total = Number(response.headers.get("Content-Length"));
  const chunks = [];
  let received = 0;
  for (const reader = response.body.getReader(); ; ) {
    const { done, value } = await reader.read();
    if (done) break;
    chunks.push(value);
    received += value.length;
    const share = total ? Math.min(received / total, 1) : 0.5;
    progress(1, share * 25, "engine", (received / 1e6).toFixed(0));
  }
  let blob = new Blob(chunks);
  const magic = new Uint8Array(await blob.slice(0, 2).arrayBuffer());
  // Certains serveurs décompressent d'eux-mêmes.
  if (magic[0] === 0x1f && magic[1] === 0x8b) {
    blob = await new Response(blob.stream().pipeThrough(new DecompressionStream("gzip"))).blob();
  }
  return WebAssembly.compile(await blob.arrayBuffer());
}

const WARNINGS = [
  [/commandes LaTeX inconnues, ignorées : (.*)/, "unknownCommands"],
  [/conversion LaTeX s'est interrompue/, "incomplete"],
  [/^img\/(\S+) ignorée/, "figure"],
];

/** Étapes comptées une à une : code du message, et position de la barre à la fin de l'étape. */
const COUNTED = { "Pages du PDF": ["pdf", 60], Figures: ["figures", null], Équations: ["equations", 95] };
/** Repères du moteur LaTeX, muet le reste du temps. */
const LANDMARKS = [
  ["Téléchargement", 28, "download"],
  ["Conversion de", 30, "latex"],
  ["post-processing", 45, "latex"],
  ["XSLT", 48, "latex"],
  ["Mise en page", 50, "layout"],
  ["Création du MOBI", 95, "mobi"],
];
let position = 26; // où en est la barre ; elle ne recule jamais
let counting = { label: "", from: 0 };

/** Traduit les messages du programme en codes, que l'interface met dans la langue choisie. */
function report(line) {
  line = line.trim();
  const count = line.match(/^(Pages du PDF|Figures|Équations) (\d+)\/(\d+)$/);
  if (line.startsWith("Avertissement")) {
    const text = line.replace(/^Avertissement\s*:\s*/, "");
    for (const [pattern, code] of WARNINGS) {
      const found = text.match(pattern);
      if (found) postMessage({ type: "warning", code, detail: found[1] ?? "" });
    }
  } else if (count) {
    const [, label, done, total] = count;
    const [code, end] = COUNTED[label];
    if (counting.label !== label) counting = { label, from: position };
    if (end) position = Math.max(position, counting.from + ((end - counting.from) * done) / total);
    progress(3, position, code, `${done}/${total}`);
  } else {
    const landmark = LANDMARKS.find(([start]) => line.startsWith(start));
    if (!landmark) return;
    // Sans LaTeX ni PDF à lire, presque tout le temps va aux équations.
    if (landmark[2] !== "layout" || position >= 30) position = Math.max(position, landmark[1]);
    progress({ download: 2, mobi: 4 }[landmark[2]] ?? 3, position, landmark[2]);
  }
}

/** Requête synchrone, permise dans un worker : le programme Rust attend la réponse. */
function get(url) {
  const request = new XMLHttpRequest();
  try {
    request.open("GET", url, false);
    request.responseType = "arraybuffer";
    request.send();
  } catch {
    return -1;
  }
  return request.status === 200 ? new Uint8Array(request.response) : -(request.status || 1);
}

onmessage = async ({ data: { engine, link, files, format } }) => {
  try {
    let module = engine;
    if (!module) {
      module = await loadEngine();
      postMessage({ type: "engine", module });
    }
    progress(2, 26, files ? "open" : "download");
    const loaded = await Promise.all((files ?? []).map(async (f) => [
        f.name.replaceAll("/", "_"),
        await f.arrayBuffer().catch(() => { throw failure("unreadable"); }),
      ]));
    const input = !files ? link : loaded.length === 1 ? `/in/${loaded[0][0]}` : "/in";
    const bytes = run(module, input, loaded, format, { get, report });
    const stem = files ? files[0].name.replace(/(\.tar)?\.[^.]+$/, "") : link.replace(/[?#].*$/, "").replace(/\/$/, "").split("/").pop().replace(/^arxiv:/i, "").replace(/\.pdf$/, "");
    postMessage({ type: "done", name: `${stem || "article"}.${format}`, bytes, mime: MIME[format] }, [bytes.buffer]);
  } catch (e) {
    if (!e.code) console.error(e);
    postMessage({ type: "error", code: e.code ?? "unknown", detail: e.detail ?? "" });
  }
};
