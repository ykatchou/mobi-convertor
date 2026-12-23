// Exécute le programme Rust, compilé pour WASI, avec un disque en mémoire.
import { ConsoleStdout, Directory, File, OpenFile, PreopenDirectory, WASI } from "./vendor/browser_wasi_shim/index.js";

/** Fonctions offertes au programme ; `get(url)` renvoie des octets, ou un code négatif en cas d'échec. */
function network(memory, get) {
  let body = new Uint8Array();
  return {
    http_get(ptr, len) {
      const url = new TextDecoder().decode(new Uint8Array(memory().buffer, ptr, len));
      const result = get(url);
      if (typeof result === "number") return result;
      body = result;
      return body.length;
    },
    http_body(ptr) {
      new Uint8Array(memory().buffer).set(body, ptr);
      body = new Uint8Array();
    },
  };
}

/**
 * Convertit `input` (lien ou chemin sous /in) et renvoie les octets du livre.
 * `files` : paires [nom, contenu]. `report` reçoit chaque message du programme.
 * `tableImages` : dessiner les tableaux.
 */
export function run(module, input, files, { get, report, tableImages = false }) {
  const contents = new Map(files.map(([name, bytes]) => [name, new File(bytes)]));
  const out = new Directory(new Map());
  const errors = [];
  const listen = (line) => {
    errors.push(line);
    if (errors.length > 40) errors.shift();
    report(line);
  };
  const root = new PreopenDirectory("/", new Map([["in", new Directory(contents)], ["out", out], ["tmp", new Directory(new Map())]]));
  const wasi = new WASI(
    ["latex-to-epub", input, "-o", "/out/livre.epub", ...(tableImages ? ["--table-images"] : [])],
    ["LATEXML_NODUMP=1"],
    [new OpenFile(new File([])), ConsoleStdout.lineBuffered(() => {}), ConsoleStdout.lineBuffered(listen), root],
    { debug: false },
  );
  const instance = new WebAssembly.Instance(module, { wasi_snapshot_preview1: wasi.wasiImport, host: network(() => instance.exports.memory, get) });
  let code;
  try {
    code = wasi.start(instance);
  } catch (e) {
    console.error(e, errors.join("\n"));
    throw failure(e instanceof RangeError || /stack|memory/i.test(e.message) ? "memory" : "crash");
  }
  const book = out.contents.get("livre.epub");
  if (code !== 0 || !book) {
    console.error(errors.join("\n"));
    const at = errors.findIndex((l) => l.startsWith("Error:"));
    throw explain(at < 0 ? "" : errors.slice(at).join(" "));
  }
  return book.data;
}

/** Erreur que l'interface sait traduire : un code, et parfois un détail. */
export function failure(code, detail = "") {
  return Object.assign(new Error(code), { code, detail });
}

/** Messages du programme, dans l'ordre où les chercher. */
const REASONS = [
  [/inaccessible depuis le navigateur/, "offline"],
  [/HTTP 404/, "notFound"],
  [/HTTP (\d+)/, "http"],
  [/ni un identifiant arXiv/, "badLink"],
  [/pages numérisées/, "scanned"],
  [/PDF illisible/, "badPdf"],
  [/aucun fichier \.tex/, "noMainTex"],
  [/format non reconnu/, "badFormat"],
  [/aucun contenu trouvé/, "empty"],
  [/conversion LaTeX impossible/, "latex"],
];

function explain(message) {
  for (const [pattern, code] of REASONS) {
    const found = message.match(pattern);
    if (found) return failure(code, found[1]);
  }
  return failure("unknown");
}
