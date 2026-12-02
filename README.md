# tq

A Quran reader for the terminal. The Arabic is not left to the terminal: tq
sets each mushaf page line for line with the Madinah mushaf's own page fonts,
turns it into a picture, and shows it with the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).
Menus, panels and the status bar are ordinary terminal text.

Status: early. It reads, navigates, searches and studies word by word. It has
been tested with automated tests and a simulated terminal, not yet in a real
one.

## Get it running

You need Rust (stable), Python 3, and a terminal that supports kitty graphics:
kitty, WezTerm, Ghostty or Konsole. On Windows use WezTerm, natively or with
WSL.

```sh
# 1. Fetch the data (about 2.5 minutes, about 115 MB, into ./data)
python3 -I scripts/fetch_extras.py
python3 -I scripts/build_db.py all

# 2. Run
cargo run --release -p tq
```

On Windows write `python` instead of `python3`.

`cargo run --release -p tq -- doctor` reports what tq found: terminal, cell
size, which renderer it chose and why, and whether the data is in place.

If the page shows as coarse coloured blocks, tq did not recognise the terminal
(this is expected inside WSL, where the terminal's environment variables do
not reach the shell). Ask for kitty graphics outright:

```sh
cargo run --release -p tq -- --gfx kitty
```

If the page looks soft or the wrong size, the terminal did not report its
pixel size (always the case on native Windows). Tell tq the size of one cell
in pixels:

```sh
TQ_CELL_PX=10x22 cargo run --release -p tq -- --gfx kitty      # sh
$env:TQ_CELL_PX="10x22"; cargo run --release -p tq -- --gfx kitty   # PowerShell
```

## Using it

```
tq                 resume where you left off
tq 2:255           open at an ayah
tq --page 42       open at a page
tq --demo          built-in demo data, no downloads needed
```

| Key | Does |
|---|---|
| `j` `k` | next / previous ayah |
| `h` `l` | next / previous page (`h` goes forward: a mushaf advances to the left) |
| `{` `}` | previous / next surah |
| `:` | jump: a surah name, `2:255`, `p 293`, `j 15` |
| `/` | search the translation or the Arabic (Tab switches) |
| `v` | page view / study view |
| `w` `b` | next / previous word in study view |
| `m` `'` | mark an ayah / jump to a mark |
| `y` | copy the reference |
| `c` | cream / night page |
| `+` `-` | Arabic size |
| `?` | every key |
| `q` | quit |

## What is inside

| Crate | Job |
|---|---|
| `tq-core` | Shared types and the two traits the others meet at |
| `tq-kitty` | The kitty graphics protocol: encode, chunk, place, delete, parse replies |
| `tq-data` | Reads `data/tq.db`: text, page layout, translation, search |
| `tq-render` | Draws a page or an ayah to pixels |
| `tq` | The app |

`docs/ARCHITECTURE.md` describes how they fit; `docs/DATA.md` describes the
database and how the data was verified.

## Data, fonts and licences

Nothing under `data/` is part of this repository. The scripts fetch it from
the original sources to your machine:

- Page layout: Quranic Universal Library (Tarteel), Madinah 1405H print.
- Page fonts (`p1.ttf` .. `p604.ttf`, `QCF_BSML.ttf`): property of the King
  Fahd Glorious Quran Printing Complex. Used unmodified; do not redistribute.
- Words, glosses and transliteration: the quran.com API.
- Arabic text check: Tanzil (CC BY 3.0).
- Translation: Pickthall, 1930.
- Fallback font: Amiri Quran (SIL OFL 1.1).

`data/SOURCES.md` (written by the build) lists every source. Several of these
carry no clear licence for redistribution; sort that out before publishing a
build that bundles them.

## Checking the work

```sh
cargo test --workspace
cargo run -p tq-render --example page -- crates/tq-render/tests/fixtures/page003.json out/p3.png
python3 scripts/kitty_shot.py target/release/tq 160x48 '<shot>q' out/shot.png 18:10
```

The last command runs tq in a pretend kitty terminal, decodes the images it
sends, and writes what the screen would show. It needs `pyte` and `Pillow`.
