# quran-tty

A Quran reader for the terminal. The Arabic is not left to the terminal: quran-tty
sets each mushaf page line for line with the Madinah mushaf's own page fonts,
turns it into a picture, and shows it with the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).
Menus, panels and the status bar are ordinary terminal text.

Status: early. It reads, navigates, searches and studies word by word. It has
been tested with automated tests and a simulated terminal, not yet in a real
one.

The project is quran-tty; the command you type is `qtty`.

![The reader: a page of the Madinah mushaf with the selected ayah highlighted, the surah list on the left and the translation on the right](docs/screenshots/reader.png)

| Reciting: a skipped ayah, marked | Tafsir: Ibn Kathir in Arabic |
|---|---|
| ![After reciting 18:10 and then 18:12, ayah 18:11 is marked red and listed as skipped](docs/screenshots/recite.png) | ![The tafsir view: the ayah on top and Ibn Kathir's Arabic commentary underneath](docs/screenshots/tafsir.png) |

| Study: ayah by ayah, word by word |
|---|
| ![The study view: each ayah in Arabic with its translation and a word-by-word gloss](docs/screenshots/study.png) |

These pictures come from `scripts/kitty_shot.py`, which runs quran-tty in a
pretend kitty terminal and draws what it sends; a real terminal uses its own
font for the text around the page.

## Install

On Linux, macOS or WSL, one command installs what is missing, builds `qtty`,
builds the Quran database and fetches the page fonts (about five minutes):

```sh
curl -fsSL https://raw.githubusercontent.com/Zulaiy/quran-tty/main/install.sh | sh
```

While the repository is private that address needs your GitHub sign-in.
With the GitHub CLI signed in (`gh auth login`, then `gh auth setup-git`):

```sh
gh api repos/Zulaiy/quran-tty/contents/install.sh -H "Accept: application/vnd.github.raw" | sh
```

What it sets up, and how:

- **A C compiler, git, Python 3** (and curl), if missing: through apt, dnf,
  pacman, zypper or Homebrew. It shows the exact command and asks before
  running it with sudo. `--yes` skips the question; `--no-sudo` only prints
  the command.
- **Rust**, if missing: through rustup, into your home folder.
- **Listening** (`--audio`): on Linux, a player (mpv).
- **Reciting** (`--recite`): the recogniser and its model (about 110 MB), on
  Linux a recorder (parec), and Node.js. If the system's Node.js is missing
  or older than 20.12, the official build is downloaded, checked against its
  published checksum and kept in quran-tty's data folder (about 200 MB);
  your system is not changed.
- `--all` is both. Run on a terminal without either flag, it asks.

Apart from the package-manager step nothing uses sudo: the command goes
into cargo's bin folder and everything else into `~/.local/share/quran-tty`.
To remove it again:

```sh
sh install.sh --uninstall           # the command only
sh install.sh --uninstall --purge   # and the data and your saved state
```

(or `curl ... | sh -s -- --uninstall`). Rust and system packages are left in
place. `sh install.sh --help` lists the options. There is no installer for
native Windows yet; use WSL, or build by hand as below.

## Get it running from a checkout

You need Rust (stable) and a terminal that supports kitty graphics: kitty,
WezTerm, Ghostty or Konsole. On Windows use WezTerm, natively or with WSL.

```sh
# 1. Fetch the mushaf page fonts (once; about 10 seconds, 93 MB)
cargo run --release -p quran-tty -- setup

# 2. Read
cargo run --release -p quran-tty

# Or install the `qtty` command once and use that from then on
cargo install --path crates/quran-tty
qtty
```

With make, the same steps have names: `make setup` builds the database and
fetches the fonts, `make run` reads, `make check` runs the tests and clippy,
and `make` on its own lists the rest.

`qtty setup` needs `data/quran-tty.db`. If your copy of the project came without it,
build it first (Python 3, about 2.5 minutes):

```sh
python3 -I scripts/fetch_extras.py
python3 -I scripts/build_db.py all
```

quran-tty works before `setup` too: it draws with the built-in Amiri Quran font and
says so. The page fonts are what make each page match the printed mushaf.

`cargo run --release -p quran-tty -- doctor` reports what quran-tty found: the terminal,
what it answered when asked about kitty graphics, the cell size, which
renderer was chosen and why, and whether the data and fonts are in place.

At startup quran-tty asks the terminal itself whether it supports kitty graphics and
how big a cell is, so this normally needs no flags. Two overrides exist:

- `--gfx kitty|blocks|text` picks the renderer yourself.
- `QURAN_TTY_CELL_PX=10x22` sets the size of one cell in pixels. Use it if the page
  looks soft or the wrong size. Native Windows needs this for now, because quran-tty
  cannot yet read the terminal's answers there (WSL can).

## Using it

```
qtty                 resume where you left off
qtty 2:255           open at an ayah
qtty --page 42       open at a page
qtty --demo          built-in demo data, no downloads needed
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
| `T` | compare translations; there, `a` adds one, `P` makes one primary, `x` hides one |
| `space` | play / pause the recitation from the selected ayah |
| `R` | repeat the ayah |
| `:reciter` | choose a reciter |
| `r` | recite yourself: quran-tty finds where you are and follows (see below) |
| `:recite test` | test your memory from the selected ayah |
| `t` | tafsir of the selected ayah (see below) |
| `m` `'` | mark an ayah / jump to a mark |
| `y` | copy the reference |
| `c` | cream / night page |
| `+` `-` | Arabic size |
| `?` | every key |
| `q` | quit |

## Listening

`space` recites from the selected ayah and carries on through the mushaf. The
page follows: the ayah is highlighted and the word being recited is marked,
on the page and in the study view. Moving to another ayah takes the
recitation with you.

Sound comes from the system's audio device on Windows and macOS. On Linux
(including WSL) quran-tty uses `mpv` or `ffplay`, so install one of them:
`sudo apt install mpv`. `qtty doctor` says what it found. `QURAN_TTY_AUDIO_PLAYER`
forces a choice: `builtin`, `mpv` or `ffplay`.

Recordings and word timings come from quran.com when first needed and are
kept under `data/audio/`, so a surah heard once plays offline.

## Reciting

Press `r` and recite. quran-tty works out where in the Quran you are, opens that
page and follows you word by word. If you skip a passage or say a word
wrongly, the words are marked red on the page and listed beside it; press
`r` again to stop and get the count. `:recite test` is the same with the
passage declared first: from the selected ayah to the end of its surah.

The recognition is [Tilawa](https://github.com/yazinsai/tilawa), which runs
on your machine. Your voice is not sent anywhere. It needs Node.js 20.12 or
newer and a one-time install:

```sh
qtty setup recite     # about 110 MB under data/recite/: packages and a 25 MB model
```

The microphone is the system's input device on Windows and macOS. On Linux
(including WSL) quran-tty records with `parec`, `arecord` or `ffmpeg`, whichever it
finds. `qtty doctor` shows a `recite` line saying what is ready.
`QURAN_TTY_MIC_COMMAND` replaces the recorder with any command that writes mono
16-bit PCM to its output (`QURAN_TTY_MIC_RATE` gives its sample rate, 16000 unless
set); that is also how to feed a recording in for a trial:

```sh
QURAN_TTY_MIC_COMMAND="ffmpeg -loglevel quiet -re -i recitation.wav -ac 1 -ar 16000 -f s16le -" qtty
```

Playing a recitation and listening to yours take turns: starting one stops
the other.

## Tafsir

Press `t` on an ayah to read a commentary on it. The ayah stays at the top;
`j`/`k` scroll the text, `f`/`b` a page at a time, `J`/`K` move to the next
or previous ayah, `esc` goes back. `s` (or `:tafsir`) chooses which tafsir:
the list covers Arabic, English, Urdu, Bengali, Russian and Kurdish works,
starting with Ibn Kathir (abridged, English).

Nothing is bundled. The text for an ayah is fetched from the quran.com API
the first time you open it and kept under `data/tafsir/`, so it is there
offline afterwards. Paragraphs in Arabic script, whether quotations in an
English tafsir or a whole Arabic one, are drawn by quran-tty like the ayahs
are, since terminals do not join Arabic letters reliably.

## What is inside

| Crate | Job |
|---|---|
| `quran-tty-core` | Shared types and the two traits the others meet at |
| `quran-tty-kitty` | The kitty graphics protocol: encode, chunk, place, delete, parse replies |
| `quran-tty-data` | Reads `data/quran-tty.db`: text, page layout, translation, search |
| `quran-tty-render` | Draws a page or an ayah to pixels |
| `quran-tty-audio` | Plays a sound file (system audio, or mpv / ffplay) and records the microphone |
| `quran-tty` | The app |

`docs/ARCHITECTURE.md` describes how they fit; `docs/DATA.md` describes the
database and how the data was verified.

## Licence

quran-tty's own code is licensed under the Apache License, Version 2.0; see
[LICENSE](LICENSE) and [NOTICE](NOTICE). That covers the code only. The
data, fonts and recognition model it uses belong to their own sources, on
their own terms, listed below.

## Data, fonts and licences

Nothing under `data/` is part of this repository. The scripts fetch it from
the original sources to your machine:

- Page layout: Quranic Universal Library (Tarteel), Madinah 1405H print.
- Page fonts (`p1.ttf` .. `p604.ttf`, `QCF_BSML.ttf`): property of the King
  Fahd Glorious Quran Printing Complex. Used unmodified; do not redistribute.
- Words, glosses and transliteration: the quran.com API.
- Arabic text check: Tanzil (CC BY 3.0).
- Translation: Pickthall, 1930. Further translations are fetched from the
  quran.com API when you add one (`T`, then `a`), into `data/user.db` on your
  machine. Their licences vary; check a translation's own terms before
  sharing it.
- Tafsir: fetched from the quran.com API when you read it, to your machine.
  The works belong to their authors and publishers; check a tafsir's own
  terms before sharing its text.
- Recitation recognition: Tilawa (`@tilawa/core`, MIT) and its model
  (weights CC BY 4.0), installed by `qtty setup recite` from npm and
  tilawa.dev; `crates/quran-tty/assets/recite/helper.mjs` is the small script quran-tty
  runs it through.
- Fallback font: Amiri Quran (SIL OFL 1.1). This one is in the repository
  (`crates/quran-tty/assets/`) and inside the binary.

`data/SOURCES.md` (written by the build) lists every source. Several of these
carry no clear licence for redistribution; sort that out before publishing a
build that bundles them.

## Checking the work

```sh
cargo test --workspace
cargo run -p quran-tty-render --example page -- crates/quran-tty-render/tests/fixtures/page003.json out/p3.png
python3 scripts/kitty_shot.py target/release/qtty 160x48 '<shot>q' out/shot.png 18:10
```

The last command runs quran-tty in a pretend kitty terminal, decodes the images it
sends, and writes what the screen would show. It needs `pyte` and `Pillow`.
`SHOT_TERMINAL=plain|wsl|silent` makes the pretend terminal behave like other
kinds, to check how quran-tty detects them.

## CI

Every push to `main` and every pull request is built and tested on Linux,
Windows and macOS by GitHub Actions (`.github/workflows/ci.yml`). Each run
also builds `qtty` in release mode on all three and keeps it for 30 days:
open the run under the repository's **Actions** tab and, under *Artifacts*,
download `qtty-windows-x86_64` (holds `qtty.exe`), `qtty-linux-x86_64` or
`qtty-macos-arm64`. On Linux and macOS, run `chmod +x qtty` after unpacking.
