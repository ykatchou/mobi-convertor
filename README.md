# paper-to-epub

Turn a scientific paper into an EPUB that reads well on an e-reader.

**Use it in your browser: https://ykatchou.github.io/paper-to-epub/**

Paste an arXiv link, or open a PDF, HTML or LaTeX file. Everything runs on your device: your files are never uploaded.
The only outside request goes to arxiv.org, to download the paper when you paste a link.

## What you get

- **Simple formulas** (`x_i`, `α ≤ 0.05`) become real text and follow the font and size you choose.
- **Other formulas** become sharp images, aligned with the text and scaled with it.
- **Wide equations** are broken at operators instead of being shrunk.
- A cover, a table of contents, and clickable footnotes, cross-references and citations.
- SVG figures are converted to PNG, and large images are scaled down.
- Tables are sized to fit the screen, or drawn as images if your e-reader breaks them.
- Font, margins and line spacing stay under the reader's control.

## Reading on a Kindle

A Kindle does not open EPUB files copied over USB. Use [Send to Kindle](https://www.amazon.com/sendtokindle) instead.
Note that it uploads the book to Amazon.

## Input formats

| Input | Notes |
|---|---|
| arXiv link or number | Uses arXiv's HTML version when there is one, then the LaTeX sources, then the PDF |
| HTML | A saved page, with its images if there are any |
| LaTeX | `.tex`, `.zip` or `.tar.gz`; no TeX installation needed |
| PDF | Less accurate, see below |

A PDF does not describe the structure of its text, so it has to be guessed. Paragraphs, headings, footnotes and columns
are rebuilt; displayed equations, tables and figures are cropped as images and kept in place. HTML and LaTeX give better
results, especially for inline formulas. Scanned PDFs are rejected.

### Limitations

- From LaTeX, TikZ drawings and `expl3` packages (such as `siunitx`) are not rendered, as they would require TeX Live.
  arXiv's HTML version usually includes them.
- PostScript (EPS) figures are not supported.
- Very wide tables are shown in small type.
- Tables drawn as images do not follow the font size, and the links inside them are lost.

## Command line

The same converter is available as a command-line program, `latex-to-epub`. Its messages are in French. There are no
prebuilt binaries, so install it from source:

```sh
cargo install --path .

latex-to-epub https://arxiv.org/abs/2612.18601v1     # or just 2612.18601v1
latex-to-epub paper.html -o paper.epub
latex-to-epub paper.pdf
latex-to-epub sources.tar.gz                         # also .tex, .zip or a folder
```

| Option | Effect |
|---|---|
| `-o FILE` | Output file |
| `--math png\|svg\|mathml` | `png` (default) works everywhere; `svg` is sharper; `mathml` suits Apple Books, Thorium and KOReader |
| `--line-width EM` | Target screen width (default: 26); lower it if you read in large type |
| `--grayscale` | Grayscale figures, for a smaller file |
| `--table-images` | Draw tables as images, for e-readers that break them (a checkbox on the web page) |
| `--from-source` | For arXiv, start from the LaTeX sources instead of the HTML |

Building requires Rust 1.100, which rustup installs automatically, plus `libxml2` and `libxslt`. macOS provides both with
Xcode. On Debian or Ubuntu, install `libxml2-dev libxslt1-dev libclang-dev` (not tested yet).

## Web page

A static page written in Elm, in English and French, that runs the Rust converter compiled to WebAssembly. It needs an
up-to-date browser (2023 or later).

```sh
./web/build.sh                              # writes web/dist
python3 -m http.server -d web/dist 8000     # then open http://localhost:8000
```

Building requires macOS or Linux with `rustup`, `elm` 0.19.3 and `cmake`. Everything else is downloaded to `target/web`.
You can host `web/dist` on any static file server. Opening `index.html` straight from disk does not work, because
browsers block WebAssembly and workers there.

- `node web/test.mjs` checks the build.
- `node web/browsers.mjs` tries it in Chrome, Firefox and Safari's engine. It needs Playwright and is run by hand.

Every push to `main` builds the page, checks it and publishes it to GitHub Pages
([workflow](.github/workflows/build.yml)).

## How it works

- LaTeX is converted by [latexml-oxide](https://github.com/dginev/latexml-oxide), a Rust version of LaTeXML, the engine
  behind arXiv's HTML. It is built into the program, along with the original LaTeX packages it needs (`texmf/`).
- Formulas are drawn by [RaTeX](https://github.com/erweixin/RaTeX), and PDF pages by
  [hayro](https://github.com/LaurenzV/hayro).

## License

Copyright © 2026 Yoann Katchourine. Free software under the [GNU GPL, version 3 or later](LICENSE).

Third-party components keep their own licenses: the LaTeX packages in `texmf/` (LPPL and MIT, see
[texmf/README.md](texmf/README.md)), the KaTeX, Lexend and STIX Two fonts (OFL), and `browser_wasi_shim` (MIT or
Apache 2.0). The published page includes the
[full list and license texts](https://ykatchou.github.io/paper-to-epub/THIRD-PARTY.txt).
