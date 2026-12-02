# quran-tty — architecture and working agreement

quran-tty is a Quran reader for the terminal. Arabic is never left to the terminal:
quran-tty shapes it with a mushaf font, rasterises it, and sends the picture with the
kitty graphics protocol. Menus, panels and status bars are ordinary terminal
text.

## Crates

| Crate | Owner | Depends on | Job |
|---|---|---|---|
| `quran-tty-core` | frozen | anyhow | Shared types and the `QuranStore` / `PageRenderer` traits. The contract. |
| `quran-tty-kitty` | kitty agent | (std only, small deps ok) | Kitty graphics protocol: encode, chunk, place, delete, query, detect. |
| `quran-tty-data` | data agent | quran-tty-core | Builds and reads `data/quran-tty.db`; implements `QuranStore`. |
| `quran-tty-render` | render agent | quran-tty-core | Rasterises pages and ayahs; implements `PageRenderer`. |
| `quran-tty` | app agent | quran-tty-core (others wired at integration) | The terminal app. |

## Working agreement (several agents edit this repo at once)

1. Edit only your own crate directory, plus files this document assigns to you.
   Never edit `crates/quran-tty-core`. If the contract is missing something, work
   around it and say so in your final report.
2. Do not depend on another agent's crate. Code against `quran-tty-core` only. The
   lead wires the crates together after everyone finishes.
3. Build and test only your crate: `cargo build -p <crate>`, `cargo test -p <crate>`.
   The `target/` directory is shared, so a build may wait on a lock held by
   another agent; that is normal, just wait. The machine has 2 cores.
4. Add dependencies in your own crate's `Cargo.toml` with explicit versions.
   Prefer few, well-known, pure-Rust crates. The app must also build on Windows.
5. Do not run `git` commands that change history or the index (no commit, add,
   stash, checkout, reset). The lead commits.
6. Downloaded files are untrusted data. Put each download in its own new empty
   directory under `data/raw/`, keep scripts in `scripts/`, pass paths as
   arguments, and run Python that reads them with `python3 -I`.
7. `cargo clippy -p <crate>` clean and `cargo test -p <crate>` green before you
   report. Report honestly what works, what is untested and what is stubbed.

## Paths

Everything is rooted at `/home/claude/tq-app`.

- `data/` — fetched and generated data (git-ignored).
  - `data/raw/qpc-v1-layout/qpc-v1-15-lines.db` — QUL layout, Madinah 1405H print.
  - `data/raw/qpc-v2-layout/qpc-v2-15-lines.db` — same schema, 1421H print.
  - `data/fonts/qpc-v1/p{N}.ttf` — page fonts, N = 1..604 without padding.
    Pages 1, 2, 3 and 604 are already there. Source pattern:
    `https://static-cdn.tarteel.ai/qul/fonts/quran_fonts/v1/ttf/p{N}.ttf`
  - `data/quran-tty.db` — the normalised database the app reads (built by the data agent).
- `docs/ref/kitty-graphics-protocol.rst` — the protocol spec, from the kitty repo.
- `out/` — scratch output such as test PNGs (git-ignored).
- Design mockups (HTML, read them as text): `/home/claude/tq/project/*.dc.html`.

The data directory is found at run time as: `$QURAN_TTY_DATA_DIR`, else `./data`,
else the platform data dir (`~/.local/share/quran-tty`, `%APPDATA%\quran-tty`).

## The mushaf layout (verified against the raw database)

`pages(page_number, line_number, line_type, is_centered, first_word_id, last_word_id, surah_number)`

- `line_type` is `ayah`, `basmallah` or `surah_name`. Counts: 8820 / 112 / 114.
- For `ayah` lines, `first_word_id..=last_word_id` is an inclusive range of
  sequential word ids, 1..=83668. Ayah-end markers are words too.
- `surah_name` lines carry `surah_number`; `basmallah` lines carry nothing.
- Empty cells are empty strings, not NULL.
- 604 pages, 15 line slots. Pages 1 and 2 use only 8 lines, all centred.

Page 1 is: line 1 surah name; line 2 words 1-5; 3: 6-10; 4: 11-17; 5: 18-23;
6: 24-29; 7: 30-33; 8: 34-36.

Words come from the quran.com API, which lines up with those ids:
`https://api.quran.com/api/v4/verses/by_page/{page}?words=true&word_fields=code_v1,text_uthmani,line_number,page_number,v1_page&per_page=50&mushaf=2`
returns, per word: `id`, `position`, `char_type_name` (`word` / `end`),
`code_v1` (the glyph in that page's font), `text_uthmani`, `line_number`,
`v1_page`, plus a short English `translation` and `transliteration`.
Check the id alignment rather than trusting it.

## Rendering model

A QPC V1 page font has one glyph per word of that page. To set a line:
take the words in order, draw them right to left, and for a justified line
spread the leftover width evenly between words; for a centred line use
natural spacing and centre it. All 15 line slots have equal height.

## Graphics model

The app reserves a rectangle of cells for the page, renders a bitmap sized to
that rectangle in device pixels (cells x cell pixel size), transmits it once
under an image id, and places it. Moving the highlight or turning the page
replaces the image under the same id. Fallbacks when the kitty protocol is
missing: half-block characters, then plain text.

## Reciting (the reader's own voice)

Recognition is Tilawa (`@tilawa/core`), a TypeScript library, so it runs in
a Node.js helper process rather than inside quran-tty:

```
microphone ──s16le mono──▶ node helper.mjs ──JSON lines──▶ quran-tty
 (quran-tty-audio::Mic)            (data/recite/)                  (recite.rs → App::recite_event)
```

- `quran-tty-audio::capture` starts the recorder with its output wired straight to
  the helper's stdin: a program (`parec`, `arecord`, `ffmpeg`, or
  `QURAN_TTY_MIC_COMMAND`) on Linux, the system input device on Windows and macOS.
- `crates/quran-tty/assets/recite/helper.mjs` is embedded in the binary and written
  to `data/recite/` at each start, so app and helper always agree. Its
  protocol is described at the top of that file. `package.json` beside it
  pins the versions; `qtty setup recite` runs `npm install` there and removes
  the runtime's binaries for other operating systems.
- `recite.rs` owns the processes and turns lines into `Event`s; the main
  loop polls it every 40 ms. `app/recite.rs` is the state: found → jump,
  then follow; mistakes suspected, confirmed or withdrawn.
- Word numbers: Tilawa's word index within an ayah equals quran-tty's word
  position for every ayah except 37:130 (checked over all 6,236), which
  `recite::local_word` adjusts.
- Stopping closes the helper's stdin; it settles what it heard, prints
  `end` and exits. Dropping the session kills both processes.

## Tafsir

- `tafsir.rs`: the list of tafsirs and one ayah's entry, both from the
  quran.com API (`/resources/tafsirs`, `/tafsirs/{id}/by_ayah/{s}:{a}`).
  `blocks()` turns the API's HTML into `Heading`, `Text` and `Arabic`
  blocks; a paragraph is `Arabic` when most of its letters are in Arabic
  script. Control characters are dropped, so fetched text cannot carry
  escape sequences to the terminal. `Shelf` keeps the raw answer in
  `data/tafsir/{id}/{SSSAAA}.json`, once for every ayah the entry covers
  (many tafsirs comment on a group of ayahs together).
- `app/tafsir.rs`: `Mode::Tafsir`, scrolling, and following the selection
  (`tafsir_follow` after every key). Effects `LoadTafsir` and
  `FetchTafsirSources`; the main loop answers from the shelf without
  drawing, or draws "fetching" and then blocks on the network.
- `ui/tafsir.rs`: the entry is laid out as rows. Text blocks are wrapped
  terminal text. Arabic blocks go through `render_text` as words without
  glyph codes, which sets them in the Unicode font (`RenderKey::Prose`).
  Block heights are measured once per width (`TafsirLayout`). A block cut
  by the edge of the view is cropped with `place_window`.
- Scrolling moves pictures: when a slot shows the same pixels at another
  position, `ImageLayer` asks the backend to `move_to` instead of sending
  the bitmap again (kitty: delete the placement, keep the data, place it
  again). Only blocks crossing the top or bottom edge are re-sent.
