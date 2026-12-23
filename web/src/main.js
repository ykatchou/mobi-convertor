// Relie l'interface Elm au convertisseur, qui tourne dans un worker.
// La langue choisie est retenue sur l'appareil ; sans choix, l'anglais.
const memory = {
  read() { try { return localStorage.getItem("language"); } catch { return null; } },
  write(code) { try { localStorage.setItem("language", code); } catch { /* stockage refusé : tant pis */ } },
};
const app = window.Elm.Main.init({ node: document.getElementById("app"), flags: memory.read() ?? "en" });
let worker = null;
let engine = null; // module WebAssembly compilé, gardé d'une conversion à l'autre
let lastUrl = null;

const reply = (message) => app.ports.receive.send(message);

function stop() {
  worker?.terminate();
  worker = null;
}

app.ports.setLanguage.subscribe(({ code, title }) => {
  document.documentElement.lang = code;
  document.title = title;
  memory.write(code);
});

app.ports.send.subscribe(({ type, source, tableImages }) => {
  stop();
  if (type !== "convert") return;
  // Un worker neuf à chaque fois : la mémoire WebAssembly ne se libère qu'avec lui.
  const mine = (worker = new Worker("worker.js", { type: "module" }));
  const warnings = [];
  mine.onmessage = ({ data }) => {
    if (mine !== worker) return;
    if (data.type === "engine") {
      engine = data.module;
    } else if (data.type === "warning") {
      warnings.push({ code: data.code, detail: data.detail });
    } else if (data.type === "done") {
      stop();
      if (lastUrl) URL.revokeObjectURL(lastUrl);
      lastUrl = URL.createObjectURL(new Blob([data.bytes], { type: "application/epub+zip" }));
      reply({ type: "done", name: data.name, url: lastUrl, size: data.bytes.byteLength, warnings });
    } else {
      if (data.type === "error") stop();
      reply(data);
    }
  };
  mine.onerror = (e) => {
    if (mine !== worker) return;
    stop();
console.error(e.message);
    reply({ type: "error", code: "engine", detail: "" });
  };
  // `files` est un FileList, transmis tel quel par Elm.
  const files = source.files ? Array.from(source.files) : null;
  mine.postMessage({ engine, link: source.link, files, tableImages });
});
