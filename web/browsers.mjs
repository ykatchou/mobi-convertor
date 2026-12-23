// Essaie web/dist dans Chromium, Firefox et WebKit (le moteur de Safari), sur écran large et sur téléphone.
// PLAYWRIGHT=chemin/vers/playwright/index.mjs node web/browsers.mjs [fichiers à convertir en plus]
import assert from "node:assert/strict";
import { createReadStream, existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const playwright = await import(process.env.PLAYWRIGHT ?? "playwright");
const here = fileURLToPath(new URL(".", import.meta.url));
const tests = join(here, "../tests");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".ttf": "font/ttf" };

// Dans un sous-dossier, comme sur GitHub Pages.
const server = createServer((request, response) => {
  const path = normalize(new URL(request.url, "http://x").pathname.replace(/^\/app\//, "/")).replace(/\/$/, "/index.html");
  const file = join(here, "dist", path);
  if (!existsSync(file)) return response.writeHead(404).end();
  response.writeHead(200, { "Content-Type": TYPES[extname(file)] ?? "application/octet-stream" });
  createReadStream(file).pipe(response);
}).listen(0, "127.0.0.1");
await new Promise((done) => server.once("listening", done));
const url = `http://127.0.0.1:${server.address().port}/app/`;

const jobs = [
  { files: [join(tests, "paper.html")], format: "EPUB", magic: [0, "PK"] },
  { files: ["main.tex", "body.tex", "refs.bib"].map((f) => join(tests, "latex", f)), format: "MOBI", magic: [60, "BOOKMOBI"] },
  ...process.argv.slice(2).map((f) => ({ files: [f], format: "MOBI", magic: [60, "BOOKMOBI"] })),
];

async function check(engine, viewport) {
  const browser = await playwright[engine].launch();
  try {
    const page = await browser.newPage({ viewport });
    const problems = [];
    page.on("pageerror", (e) => problems.push(String(e)));
    page.on("console", (m) => m.type() === "error" && problems.push(m.text()));
    await page.goto(url);
    assert.ok(await page.getByText("Everything stays in your browser").isVisible());
    const width = await page.evaluate(() => document.documentElement.scrollWidth);
    assert.ok(width <= viewport.width, `la page déborde : ${width} px`);
    for (const { files, format, magic } of jobs) {
      const start = Date.now();
      await page.setInputFiles("#file", files);
      await page.getByRole("button", { name: format }).click();
      await page.getByRole("button", { name: "Convert", exact: true }).click();
      const link = page.getByRole("link", { name: "Download" });
      await link.or(page.getByRole("alert")).waitFor({ timeout: 180_000 });
      if (!(await link.isVisible())) throw new Error(`${engine}, ${files[0]} : ${await page.getByRole("alert").textContent()} ${problems}`);
      const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
      const book = readFileSync(await download.path());
      assert.equal(book.subarray(magic[0], magic[0] + magic[1].length).toString(), magic[1]);
      console.log(`${engine} ${viewport.width} px : ${download.suggestedFilename()}, ${book.length} octets, ${Date.now() - start} ms`);
      await page.getByRole("button", { name: "Convert another paper" }).click();
    }
    assert.deepEqual(problems, []);
  } finally {
    await browser.close();
  }
}

const wide = { width: 1280, height: 860 }, phone = { width: 375, height: 700 };
const results = await Promise.allSettled([check("chromium", phone), check("firefox", wide), check("webkit", phone)]);
server.close();
for (const r of results) if (r.status === "rejected") console.error(r.reason);
process.exit(results.some((r) => r.status === "rejected") ? 1 : 0);
