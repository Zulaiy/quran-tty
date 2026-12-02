# quran-tty data: sources, build, schema, verification

Everything quran-tty reads lives in one SQLite file, `data/quran-tty.db`, built by
`scripts/build_db.py` from downloaded sources. `crates/quran-tty-data` reads it and
implements `quran_tty_core::QuranStore`. Nothing under `data/` is committed to git.

The database describes one mushaf: the Madinah 1405H print ("QPC V1"), 604
pages of 15 lines, 83 668 word slots.

## Building

```
python3 -I scripts/build_db.py all      # fetch + fonts + build + verify
python3 -I scripts/build_db.py fetch    # quran.com API, Tanzil, reference PDF  (about 90 s)
python3 -I scripts/build_db.py fonts    # 604 page fonts + open fonts           (about 50 s)
python3 -I scripts/build_db.py build    # data/quran-tty.db, no network                (about 2.5 s)
python3 -I scripts/build_db.py verify   # checks, exit status 1 on failure      (about 3.5 s)
```

Python 3 standard library only. A build from an empty cache takes about two and
a half minutes on this machine; with the cache in place `all` takes 7 seconds.

The script is polite and resumable: at most 4 requests at a time (3 for the
API), a short pause after each, retries with exponential backoff, no retry on
403/404/407. Every response is cached under `data/raw/<source>/` with a
`MANIFEST.json` (URL, UTC time, size, SHA-256). A cached file is never fetched
again unless the URL it was fetched with changes. Downloaded content is only
parsed (JSON, SQLite, text, sfnt tables), never executed.

`build` refuses to write a database when a structural check fails, and writes
to `quran-tty.db.tmp` first, so a half-built file never replaces a good one.

## Sources

`data/SOURCES.md` (generated) and the `sources` table list every source with
URL, fetch time, hash and licence. In short:

| What | From | In quran-tty.db | Licence status |
|---|---|---|---|
| Page layout (lines, word ranges) | QUL `qpc-v1-15-lines.db` | yes | published by QUL for Quran apps; no formal licence text |
| Words, ayah text, juz/hizb, surah names, gloss, transliteration | quran.com API v4 | yes | no licence stated; Arabic text equals Tanzil (CC BY 3.0, verbatim); word-by-word data appears to derive from corpus.quran.com (GPL). **Unclear** |
| English translation | Pickthall 1930, Tanzil's file | yes | public domain |
| Arabic text for checking | Tanzil Uthmani 1.1 | no | CC BY 3.0, verbatim |
| Page fonts `fonts/qpc-v1/p{N}.ttf` | QUL CDN | no | property of the King Fahd Complex; unmodified, not redistributed in git |
| `fonts/open/digitalkhatt-*.{ttf,otf}` | DigitalKhatt on GitHub, pinned commits | no | SIL OFL 1.1 |
| Reference PDF of the old Madinah mushaf | DigitalKhatt | no | reference only |

An "About" screen should credit Tanzil (with a link to tanzil.net), Quran.com,
QUL/Tarteel, the King Fahd Complex, the Quranic Arabic Corpus and DigitalKhatt;
`Store::sources()` returns the rows.

## What the quran.com API really returns

Request, per mushaf page (604 requests):

```
/verses/by_page/{page}?words=true
   &word_fields=code_v1,code_v2,text_uthmani,text_qpc_hafs,text_imlaei,v1_page,line_v1,v2_page,line_v2,page_number,line_number,location
   &fields=text_uthmani,text_imlaei,text_imlaei_simple,v1_page,v2_page&per_page=50&mushaf=2
```

Findings that the build depends on (all re-checked by `verify`):

* **The `mushaf=` parameter changes nothing observable.** `/mushafs` lists id 2
  as "QCF V1" and id 1 as "QCF V2", but `by_page` selected the same verses for
  `mushaf=1`, `2`, `5` and no parameter (always by V1 page: 5:77 comes with
  page 121, its V1 page, never with 120, its V2 page), and the word fields
  were identical for `mushaf=1` and `mushaf=2` wherever compared (pages 2-8
  and three single ayahs). The generic word fields `page_number` / `line_number` follow whichever glyph code is requested
  (V1 values with only `code_v1`, V2 values as soon as `code_v2` is present).
  The build therefore uses only the explicit fields `v1_page`, `line_v1`,
  `code_v1`. Proof of which is which: grouping words by `v1_page`/`line_v1`
  reproduces the V1 layout on all but 4 of 8820 lines and fails on 4692 lines
  against the V2 layout; `v2_page`/`line_v2` reproduces the V2 layout on all
  but 8 lines and fails on 4693 lines against V1.
* **API word ids are not layout ids** (they agree for 5 words of 83 668). The
  layout id of a word is its rank when all words are ordered by surah, ayah,
  position.
* `pagination.total_records` is sometimes one too high; the build ignores it
  and checks instead that every one of the 6236 ayahs arrives exactly once.
* Verse-level `text_uthmani` has a leading space in 110 first ayahs; trimmed.

## Repairs: where the build deviates from the API

The layout database is the authority for page and line. The API is the source
of words and glyph codes. They disagree in a handful of places; each was
settled with the page fonts (see "line widths" below) and is recorded in
`meta.repairs`.

1. **Three words split in two.** The API follows the Tanzil spelling and has
   one word `بَعْدَ مَا` at 2:181:3, 8:6:4 and 13:37:8. The mushaf, its fonts and
   the layout have two words. They are split, which makes 83 665 API words
   into 83 668 layout words. Positions inside those three ayahs are renumbered
   (2:181 has 15 positions, not 14). The gloss and transliteration of the two
   halves (`after` / `baʿda`, `what` / `mā`) are the only study data written by
   hand; the API has `after what` / `baʿdamā` for the pair.
2. **Glyph codes of page 254 renumbered.** At 13:37:8 the API gives one glyph
   code for the two words, although the font has one glyph for each. From there
   to the end of page 254 every `code_v1` is one step behind the font (93
   words would be drawn as the word before them). On every page the codes are
   the first *n* entries of one fixed sequence (U+FB51..U+FBB1, U+FBD3..U+FC33),
   so the page is renumbered from that sequence.
3. **Two words on the wrong line in the API**: 8:6:11 `وَهُمْ` (API line 11,
   layout line 12 of page 177) and 36:52:11 `وَصَدَقَ` (API line 12, layout
   line 13 of page 443). The layout is right (line widths, and the reference
   PDF shows both words opening the lower line); the API's `line_v1` is ignored.
4. **Sajdah sign of 38:24 moved to the next word's glyph.** The print breaks
   the line between `وَأَنَابَ` and the sajdah sign, which opens line 12 of
   page 454 in front of the ayah number. The API attaches the sign's glyph to
   `وَأَنَابَ`. The glyph (not the text) is moved to the end marker, whose glyph
   string is therefore two code points.
5. **Word text.** A word's text is taken from the API only when it equals the
   verse-level token with nothing but tanween-variant marks (U+06ED, U+06E2)
   inserted. 17 word texts fail that (stray space inside a word, a missing
   space before a pause mark, different mark order, a different alef) and are
   replaced by the verse-level token; 2 more only lose a stray space or
   U+200F. `data/verify-report.json` lists each.
6. **Sajdah numbering** follows the 15 signs in the text. The API's
   `sajdah_number` knows 14 of them (not 22:77).
7. **Translation**: three transcription slips in Tanzil's file are corrected
   (see "Translations").

## Schema (`PRAGMA user_version` = 1, `application_id` = 0x74713031)

```
meta(key PK, value)
    schema_version, built_at, generator, mushaf, default_translation,
    api_mushaf_id, fold_version, counts (JSON), repairs (JSON)

sources(id PK, title, provides, url, fetched_at, fetched_to, files, bytes,
        sha256, licence, licence_url, bundled, note)

mushaf(id PK, name, source_name, pages, lines_per_page, words, font_pattern, source_id)
    one row: 'qpc-v1', 'Madinah 1405H', ..., 604, 15, 83668, 'qpc-v1/p{page}.ttf'

surahs(number PK, name_ar, name_translit, name_simple, name_complex, name_en,
       ayah_count, revelation, revelation_order, bismillah_pre,
       first_page, last_page, title_page, first_word_id, last_word_id)

ayahs(id PK 1..6236, surah, ayah, text, text_imlaei, page, last_page,
      juz, hizb, rub, sajdah, first_word_id, last_word_id, transliteration,
      fold_uthmani, fold_imlaei, UNIQUE(surah, ayah))        index: ayahs_page(page)

words(id PK 1..83668, surah, ayah, position, kind, text, text_qpc, text_imlaei,
      glyph, page, line, gloss, translit, UNIQUE(surah, ayah, position))
                                                             index: words_page(page, line)

lines(page, line, type, centered, first_word_id, last_word_id, surah, PK(page, line))

pages(page PK, juz, hizb, rub, first_surah, first_ayah, last_surah, last_ayah,
      first_word_id, last_word_id)

translations(id PK, language, name, translator, year, direction, is_default, licence, source_id)
translation_texts(translation_id, surah, ayah, text, text_folded, PK(translation_id, surah, ayah))
```

Notes on columns:

* `words.id` is the layout word id. `lines.first_word_id..last_word_id` is an
  inclusive range of them; the ranges of the `ayah` lines partition 1..83668
  in page and line order. `words.page` and `words.line` are copied from the
  layout, so they always agree with `lines`.
* `words.kind` is `word` or `end` (the ayah-end marker, always the last word of
  its ayah; its `text` is the ayah number in Arabic-Indic digits).
* `words.glyph` is a string to draw with that page's font,
  `fonts/qpc-v1/p{page}.ttf`. It is usually one code point, but **not always**:
  4381 words have two (the word and its pause mark, or for 38:24 the sajdah
  sign and the end marker), 196 have `X Y` with a real U+0020 between two
  glyphs (the rub-el-hizb sign ۞ and the first word of the ayah), one has four
  characters (36:52:6, two pause marks). Draw every character of the string in
  order, right to left; the space has an advance in the font.
* `lines.type` is `ayah`, `basmala` or `surah_name` (the layout's `basmallah`
  is renamed). `first_word_id`/`last_word_id` are NULL unless `ayah`; `surah`
  is NULL unless `surah_name`. Empty strings of the source are NULL here.
* `surahs.first_page` is the page of ayah 1. For 21 surahs the title band is
  the last line of the page before (`title_page`): 4, 10, 22, 23, 24, 26, 27,
  32, 33, 37, 38, 45, 47, 53, 60, 64, 65, 80, 82, 86, 91.
* `surahs.name_translit` is the API's `name_complex` with its legacy letters
  mapped to the usual ones (ĥ→ḥ, ţ→ṭ, ş→ṣ, đ→ḍ, final á→ā): `Al-Fātiḥah`.
  `name_simple` is plain ASCII, `name_complex` is the API's own form.
* `ayahs.page` is the page of the ayah's first word, `last_page` the page of
  its end marker. `pages.juz`/`hizb`/`rub` are those of the first ayah that has
  a word on the page (four pages have a juz boundary further down).
* `ayahs.transliteration` is the word transliterations joined by spaces.
* Several translations coexist: add a row to `translations` and 6236 rows to
  `translation_texts`. The one with `is_default = 1` is what
  `Ayah::translation` carries unless `Store::set_translation` picks another.

A second mushaf (for example the 1421H print, whose layout is already in
`data/raw/qpc-v2-layout`) would be a second database file with the same
schema; page, line and glyph are per-print, so they are not shared.

## The three spellings of the Arabic

| Column | What | Use |
|---|---|---|
| `ayahs.text` | verse-level Uthmani text, equal to Tanzil 1.1 | reading, copying, search highlight |
| `words.text` | the same tokens, plus U+06ED / U+06E2 after tanween where the API marks the tanween variant (7247 words) | Unicode fonts that follow the Tanzil encoding |
| `words.text_qpc` | King Fahd Complex "Hafs" encoding (sukun U+06E1, open tanween U+08F0..U+08F2, pause mark attached without a space) | KFGQPC and DigitalKhatt Unicode fonts |
| `words.text_imlaei`, `ayahs.text_imlaei` | modern spelling with vowels | search, display for learners |

Guaranteed and tested for every ayah: `ayahs.text` equals its words' `text`
joined by single spaces once U+06ED and U+06E2 are deleted from the words. A
word with a pause mark holds two space-separated tokens (`ٱلْقَيُّومُ ۚ`).

The rub-el-hizb sign ۞ (U+06DE) is part of the text of 199 ayahs and of the
first word of each; the sajdah sign ۩ (U+06E9) is part of 15. Search ignores
both.

`Store::set_word_text(WordText::{Uthmani, QpcHafs, Imlaei})` chooses which
spelling `Word::text` carries; the default is `Uthmani`.

## Search

`ayahs.fold_uthmani`, `ayahs.fold_imlaei` and `translation_texts.text_folded`
are written by the build script; the crate folds the query the same way
(`crates/quran-tty-data/src/fold.rs`) and a test checks that both implementations
give the same string for every ayah. Folding Arabic:

* removes U+0640 tatweel, U+064B..U+065F (harakat, maddah, hamza above/below),
  U+0670 dagger alef, U+0610..U+061A, U+06D6..U+06ED (pause marks, small
  letters, ayah-end, rub-el-hizb and sajdah signs), U+0898..U+089F,
  U+08CA..U+08FF, and the invisible format characters U+200B..U+200F,
  U+202A..U+202E, U+2060..U+2069, U+FEFF;
* maps آ أ إ ٱ ٲ ٳ ٵ to ا, ؤ to و, ئ and ى and ی to ي, ة to ه, ک to ك;
* collapses white space to single spaces and trims.

The translation is folded to lower case with single spaces.

A query is first looked for as one phrase (substring of the folded text). Only
if no ayah holds the phrase is it split at spaces and matched as "every term
occurs". Arabic is matched against both the Uthmani and the imlaei fold, so
`العالمين`, `الكتاب`, `ابراهيم` typed in modern spelling find the ayahs that the
mushaf writes with a dagger alef. Hits are in mushaf order.

`SearchHit::span` is a byte range of the translation text, or of
`Ayah::text` for Arabic. It is letter-exact (with the marks of the last
letter included) when the Uthmani fold holds the match; when only the imlaei
fold does, it is widened to the whole words that hold it.

## Verification (`build_db.py verify`, numbers of 2 December 2026)

Full output: `data/verify-report.json`.

* **Counts**: 114 surahs, 6236 ayahs, 604 pages, 83 668 words (83 665 API
  words + 3 splits) = the layout's maximum word id; ids contiguous from 1;
  6236 end markers, each the last word of its ayah and reading its number.
* **Lines, every page**: the layout has 9046 lines, 8820 of them `ayah`
  lines. Grouping the API's words by `v1_page`/`line_v1` reproduces 8816 of
  them. The 4 that differ are the two words of repair 3: page 177 lines 11
  and 12, page 443 lines 12 and 13. The database takes page and line from the
  layout, so it reproduces all 8820.
* **Glyphs**: all 604 fonts present; 88 247 glyph code points (and 197 spaces)
  checked against each page font's cmap: 0 missing, 0 with an empty outline.
  The standard-library cmap/hmtx reader in the script was compared once with
  fontTools on every used glyph of all 604 fonts: no disagreement.
* **Line widths**, the test that catches a wrong word-to-line or word-to-glyph
  assignment: a page font is cut so that every full line of the page fills the
  text width, so the advances of a justified line's glyphs must add up to the
  same total. 8800 justified lines measured; all within 3.3% of their page's
  median (worst 3.09%, median spread per page 0.94%). With the API's own codes
  and no repairs, 8 lines on pages 254 and 454 fail; that is how repairs 2 and
  4 were found. All four places where the API and the layout disagree (pages
  177, 254, 443, 454) were then confirmed by eye against the DigitalKhatt PDF
  of the old Madinah mushaf; no other page was compared with a picture. A
  misplaced word narrower than about a thirtieth of the line could escape the
  width test.
* **Arabic against Tanzil Uthmani 1.1** (an independent edition), all 6236
  ayahs: 5925 byte-for-byte equal; 112 equal once the basmala that Tanzil
  prints in front of ayah 1 of every surah but 1 and 9 is removed (in surahs
  95 and 97 Tanzil writes it with a shadda on the first letter); 199 equal
  once the rub-el-hizb sign is removed (the Tanzil file was fetched without
  it); 0 different. Spot checks 1:1-7, 2:255, 112:2-4 and the random picks
  10:9, 56:19, 21:62, 2:89, 88:15 (seed 20261202) are byte-for-byte equal;
  112:1 is equal after the basmala is removed.
* **Anchors**: 2:255 is on page 42; surah 18 starts on page 293; page 604
  holds surahs 112, 113, 114. The API's `chapters.pages` agrees with the page
  of ayah 1 for all 114 surahs. Juz start pages are the familiar
  1, 22, 42, ..., 582.
* **Database**: `PRAGMA integrity_check` ok; words and ayahs in the file are
  identical to the verified set; every line range agrees with `words`.

## Translations

`en.pickthall`: *The Meaning of the Glorious Koran*, Mohammed Marmaduke
Pickthall, first published in 1930. The translator died in 1936. Public domain
in life+70 countries since 2007 and in the United States since 1 January 2026.

The text is Tanzil's file (dated 4 September 2010). It was compared with
quran.com's copy of the same translation (resource 19); they differ in 6
ayahs. Three are plain transcription slips in Tanzil's file and are corrected
(the build stops if either copy changes):

| Ayah | Tanzil file | Used |
|---|---|---|
| 2:96 | would **be** no means remove | would **by** no means remove |
| 5:107 | for **them** indeed we should be | for **then** indeed we should be |
| 31:14 | concerning his **partners** | concerning his **parents** |

The other three are left as Tanzil has them: 4:1 "the wombs (that bare you)"
(quran.com: "bore"), 64:13 "There is no Allah save Him" (quran.com: "no god
except Him"), 114:3 "The god of mankind" (quran.com: "God").

Doubt to keep in mind: the e-text that circulates (Tanzil, quran.com and the
copies made from them) is not a letter-exact transcription of the 1930 print;
2:255 for instance reads "no deity save Him" in all of them. The work is public
domain either way, but it has not been collated against the printed book.

## Fonts on disk

* `data/fonts/qpc-v1/p1.ttf` .. `p604.ttf`: 604 files, 94 980 116 bytes,
  from `https://static-cdn.tarteel.ai/qul/fonts/quran_fonts/v1/ttf/p{N}.ttf`.
  Manifest: `data/fonts/qpc-v1.MANIFEST.json`. Unmodified.
* `data/fonts/open/digitalkhatt-oldmadina.ttf` (2.6 MB, glyf) and `.otf`
  (1.7 MB, CFF2): "DigitalKhatt Old Madina" 0.1, the script of the 1405H
  mushaf as a Unicode font. `digitalkhatt-newmadina.otf` (13.5 MB, variable
  CFF2): the 1420H script. Both SIL OFL 1.1, licence texts beside them.
  Manifest: `data/fonts/open.MANIFEST.json`. They have a 90-entry cmap and do
  everything in GSUB/GPOS, so they need a real OpenType shaper; which text
  encoding suits them best (`text_qpc` is the likely one) has not been tested
  here.
* `QCF_BSML.ttf` and `AmiriQuran.ttf` belong to the render crate and are not
  fetched by this script.
