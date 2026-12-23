# latex-to-epub

Convertit un article scientifique (arXiv, PDF, HTML ou LaTeX) en EPUB agréable à lire sur liseuse,
en ligne de commande ou dans une [page web](#page-web) qui travaille entièrement dans le navigateur.

```sh
cargo install --path .

latex-to-epub https://arxiv.org/abs/2612.18601v1     # ou simplement 2612.18601v1
latex-to-epub article.html -o article.epub
latex-to-epub article.pdf
latex-to-epub sources.tar.gz                         # .tex, .zip ou dossier également
```

## Ce que fait la conversion

- **Formules simples** (`x_i`, `α ≤ 0.05`) en vrai texte : elles suivent la police et la taille choisies.
- **Autres formules** en images nettes, alignées sur la ligne de base et dimensionnées en `em`.
- **Équations trop larges** coupées aux opérateurs plutôt que réduites.
- Table des matières, notes de bas de page, renvois et citations cliquables, couverture.
- Figures SVG converties en PNG, grandes images réduites.
- Police, marges et interligne laissés au choix du lecteur.

## Options

| Option | Effet |
|---|---|
| `-o FICHIER` | fichier produit |
| `--math png\|svg\|mathml` | `png` (défaut) marche partout ; `svg` est plus net ; `mathml` convient à Apple Books, Thorium ou KOReader |
| `--line-width EM` | largeur d'écran visée (26 par défaut) ; diminuer si vous lisez en gros caractères |
| `--grayscale` | figures en niveaux de gris, fichier plus léger |
| `--from-source` | pour arXiv, partir du LaTeX plutôt que du HTML |

## Entrées LaTeX

Rien à installer : ni TeX Live, ni outil externe. Le moteur d'arXiv,
[latexml-oxide](https://github.com/dginev/latexml-oxide), est compilé dans l'exécutable avec les définitions des
packages courants (`texmf/` contient ceux qu'il lui faut en version d'origine). Les figures PDF sont dessinées par
[hayro](https://github.com/LaurenzV/hayro).

Pour arXiv, la version HTML est utilisée quand elle existe ; `--from-source` force le passage par le LaTeX.

La compilation demande Rust 1.100 (installé automatiquement par rustup) ainsi que `libxml2` et `libxslt`, fournis par
macOS avec Xcode ; sous Debian/Ubuntu : `apt install libxml2-dev libxslt1-dev libclang-dev`.

## Entrées PDF

Un PDF ne contient pas la structure du texte : elle est devinée. Les paragraphes, titres, notes et colonnes sont
reconstitués ; équations hors-texte, tableaux et figures sont découpés en images à leur place. Le résultat est moins
bon qu'à partir du HTML ou du LaTeX, surtout pour les formules au fil du texte. Les PDF numérisés sont refusés.

## Page web

Une page statique en Elm, en anglais (par défaut) et en français, qui exécute ce même programme compilé en
WebAssembly. Rien n'est envoyé : les fichiers ouverts ne quittent pas l'ordinateur, et seul arXiv est contacté, pour
télécharger l'article demandé. Le style reprend le système « Liseré » du portfolio ; les textes sont dans
`web/src/I18n.elm`.

```sh
./web/build.sh                              # produit web/dist
python3 -m http.server -d web/dist 8000     # puis http://localhost:8000
```

`web/dist` se dépose tel quel sur n'importe quel hébergement de fichiers. Ouvrir `index.html` directement depuis le
disque ne marche pas : les navigateurs y bloquent WebAssembly et les workers.

La construction demande `rustup`, `elm` 0.19.3, `cmake`, et macOS ou Linux ; le reste (SDK WASI, libxml2, libxslt, copie adaptée du moteur
LaTeX) est téléchargé dans `target/web`. `node web/test.mjs` vérifie le résultat, et
`web/browsers.mjs` l'essaie dans Chrome, Firefox et Safari (à lancer à la main, avec Playwright).

## Publication

À chaque envoi sur `main`, `.github/workflows/build.yml` construit la page, la vérifie avec `web/test.mjs`, puis la
publie sur GitHub Pages si le dépôt est public (*Settings > Pages > Source : GitHub Actions*).
Le même fichier WebAssembly sert sur tous les processeurs et tous les systèmes. Il faut un navigateur à jour (2023 ou
plus récent).

La ligne de commande n'est pas distribuée : `cargo build --release` la compile.

## Limites

- Un Kindle n'ouvre pas les EPUB copiés par câble : passer par [Send to Kindle](https://www.amazon.com/sendtokindle), qui
  envoie le livre à Amazon.
- Depuis le LaTeX, les schémas TikZ et les packages `expl3` (`siunitx`...) ne sont pas rendus : ils exigeraient TeX Live.
  Préférer alors la version HTML d'arXiv, qui les contient.
- Les figures PostScript (EPS) ne sont pas prises en charge.
- Les tableaux très larges sont affichés en petits caractères.

## Licence

Copyright © 2026 Yoann Katchourine. Logiciel libre sous [GPL, version 3 ou ultérieure](LICENSE).

Les composants tiers gardent leur licence : packages LaTeX de `texmf/` (LPPL et MIT, voir
[texmf/README.md](texmf/README.md)), polices KaTeX, Lexend et STIX Two (OFL), `browser_wasi_shim` (MIT ou Apache 2.0).
La page publiée contient la liste complète et les textes dans `THIRD-PARTY.txt`.
