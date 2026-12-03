#!/usr/bin/env python3
"""Fetch, verify and normalise the data quran-tty reads into one SQLite file.

Run from anywhere, always with ``-I`` (isolated mode), standard library only:

    python3 -I scripts/build_db.py all            # fetch + fonts + build + verify
    python3 -I scripts/build_db.py fetch          # API pages, chapters, translation, Tanzil text
    python3 -I scripts/build_db.py fonts          # the 604 QPC V1 page fonts
    python3 -I scripts/build_db.py build          # data/quran-tty.db from the cache (no network)
    python3 -I scripts/build_db.py verify         # checks; exit status 1 if any hard check fails

Everything downloaded is cached under ``data/raw/<source>/`` (one directory per
source) with a ``MANIFEST.json`` that records URL, fetch time, size and SHA-256
of every file. Nothing that is already cached is downloaded again, so every
stage can be interrupted and re-run. At most four requests run at a time, with
retries and exponential backoff.

Downloaded content is treated as untrusted data: it is parsed (JSON, SQLite,
plain text, sfnt tables) and never executed or imported.

The schema this script writes is documented in docs/DATA.md.
"""

import argparse
import concurrent.futures
import datetime
import hashlib
import http.client
import json
import os
import random
import sqlite3
import struct
import sys
import threading
import time
import urllib.error
import urllib.request

SCHEMA_VERSION = 1
APPLICATION_ID = 0x74713031  # "tq01"

API = "https://api.quran.com/api/v4"
FONT_URL = "https://static-cdn.tarteel.ai/qul/fonts/quran_fonts/v1/ttf/p{page}.ttf"
TANZIL_UTHMANI_URL = (
    "https://tanzil.net/pub/download/index.php"
    "?quranType=uthmani&outType=txt-2&agree=true&marks=true&sajdah=true&tatweel=true"
)
TANZIL_TRANS_URL = "https://tanzil.net/trans/?transID={id}&type=txt-2"

# Openly licensed (SIL OFL 1.1) Unicode fonts of the Madinah script, built by
# the DigitalKhatt project, pinned to a commit. They need an OpenType shaper.
_DK = "https://raw.githubusercontent.com/DigitalKhatt/"
_DK_OLD = _DK + "oldmadinafont/1cafa8f3bddadc1648d0a81c6fd359248289f3b4/"
_DK_NEW = _DK + "madinafont/726c02f2eb44c57c66731651e0cfeebd96f1c7db/"
_OFL = "SIL Open Font License 1.1 (c) DigitalKhatt contributors; licence text beside the font"
OPEN_FONTS = [
    dict(file="digitalkhatt-oldmadina.ttf", url=_DK_OLD + "fonts/oldmadina.ttf", licence=_OFL,
         title="DigitalKhatt Old Madina (TrueType outlines), script of the 1405H Madinah mushaf",
         note="Family name 'DigitalKhatt Old Madina', version 0.1. Unmodified; only the file name differs."),
    dict(file="digitalkhatt-oldmadina.otf", url=_DK_OLD + "fonts/oldmadina.otf", licence=_OFL,
         title="DigitalKhatt Old Madina (CFF2 outlines)",
         note="Same font as the .ttf with CFF2 outlines."),
    dict(file="digitalkhatt-oldmadina-OFL.txt", url=_DK_OLD + "LICENSE", licence="licence text",
         title="OFL 1.1 text for DigitalKhatt Old Madina", note=None, text=True),
    dict(file="digitalkhatt-newmadina.otf", url=_DK_NEW + "madina.otf", licence=_OFL,
         title="DigitalKhatt New Madina (variable, CFF2), script of the 1420H Madinah mushaf",
         note="Family name 'DigitalKhatt New Madina', version 0.1. Not the 1405H script; variable font."),
    dict(file="digitalkhatt-newmadina-OFL.txt", url=_DK_NEW + "LICENSE", licence="licence text",
         title="OFL 1.1 text for DigitalKhatt New Madina", note=None, text=True),
]

# DigitalKhatt's typeset reproduction of the old (1405H) Madinah mushaf, one
# PDF page per mushaf page after a cover page. Not used by the build; it is
# the independent picture the line-break findings were checked against.
REFERENCE_PDF_URL = _DK_OLD + "old_Madinah_mushaf.pdf"

USER_AGENT = "quran-tty-data-builder/0.1 (python-urllib)"
MAX_PARALLEL = 4  # hard ceiling on simultaneous requests
API_WORKERS = 3
FONT_WORKERS = 4
PAUSE = 0.15  # seconds each worker rests after a request
RETRIES = 6

PAGES = 604
SURAHS = 114
AYAHS = 6236
WORDS = 83668

WORD_FIELDS = ("code_v1,code_v2,text_uthmani,text_qpc_hafs,text_imlaei,"
               "v1_page,line_v1,v2_page,line_v2,page_number,line_number,location")
VERSE_FIELDS = "text_uthmani,text_imlaei,text_imlaei_simple,v1_page,v2_page"

# /mushafs lists id 2 as "QCF V1" (the 1405H print) and id 1 as "QCF V2".
# The parameter is sent for intent, but it was observed to change nothing in
# the by_page responses (same verses for mushaf=1, 2, 5 or none; same word
# fields for 1 and 2 wherever compared), and the generic word fields
# page_number / line_number follow whichever glyph code is requested: V1
# values with only code_v1, V2 values once code_v2 is asked for as well. So
# this script never reads the generic
# fields: it uses the explicit per-print fields v1_page + line_v1 + code_v1,
# and verify proves those against the layout database on every page.
API_MUSHAF_V1 = 2

PRIMARY_TRANSLATION = "en.pickthall"
QURAN_COM_PICKTHALL_ID = 19


# --------------------------------------------------------------------------
# Small helpers
# --------------------------------------------------------------------------

def log(msg):
    print(msg, file=sys.stderr, flush=True)


def utcnow():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def mtime_iso(path):
    t = datetime.datetime.fromtimestamp(os.path.getmtime(path), datetime.timezone.utc)
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


class Paths:
    def __init__(self, root):
        self.root = os.path.abspath(root)
        self.data = os.path.join(self.root, "data")
        self.raw = os.path.join(self.data, "raw")
        self.api = os.path.join(self.raw, "quran-com-api")
        self.tanzil = os.path.join(self.raw, "tanzil-quran-text")
        self.tanzil_trans = os.path.join(self.raw, "tanzil-translations")
        self.reference = os.path.join(self.raw, "digitalkhatt-oldmadinafont")
        self.layout_v1 = os.path.join(self.raw, "qpc-v1-layout", "qpc-v1-15-lines.db")
        self.layout_v2 = os.path.join(self.raw, "qpc-v2-layout", "qpc-v2-15-lines.db")
        self.fonts = os.path.join(self.data, "fonts", "qpc-v1")
        self.fonts_manifest = os.path.join(self.data, "fonts", "qpc-v1.MANIFEST.json")
        self.fonts_open = os.path.join(self.data, "fonts", "open")
        self.fonts_open_manifest = os.path.join(self.data, "fonts", "open.MANIFEST.json")
        self.db = os.path.join(self.data, "quran-tty.db")
        self.sources_md = os.path.join(self.data, "SOURCES.md")
        self.report = os.path.join(self.data, "verify-report.json")

    def api_page(self, page, part=1, base=None):
        base = base or self.api
        name = "page-%03d.json" % page if part == 1 else "page-%03d.part%d.json" % (page, part)
        return os.path.join(base, "by_page", name)

    def font(self, page):
        return os.path.join(self.fonts, "p%d.ttf" % page)


# --------------------------------------------------------------------------
# Polite, resumable downloading
# --------------------------------------------------------------------------

class Manifest:
    """url / time / size / hash of every cached file of one source."""

    def __init__(self, path, base_dir):
        self.path = path
        self.base = base_dir
        self.lock = threading.Lock()
        self.entries = {}
        if os.path.exists(path):
            with open(path, "r", encoding="utf-8") as f:
                self.entries = json.load(f)

    def rel(self, file_path):
        return os.path.relpath(file_path, self.base).replace(os.sep, "/")

    def has(self, file_path):
        return self.rel(file_path) in self.entries

    def get(self, file_path):
        return self.entries.get(self.rel(file_path))

    def record(self, file_path, url, fetched_at=None, note=None):
        entry = {
            "url": url,
            "fetched_at": fetched_at or utcnow(),
            "bytes": os.path.getsize(file_path),
            "sha256": sha256_file(file_path),
        }
        if note:
            entry["note"] = note
        with self.lock:
            self.entries[self.rel(file_path)] = entry
            self._save()

    def _save(self):
        os.makedirs(os.path.dirname(self.path), exist_ok=True)
        tmp = self.path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(self.entries, f, indent=1, sort_keys=True)
        os.replace(tmp, self.path)

    def fetch_span(self):
        times = sorted(e["fetched_at"] for e in self.entries.values())
        return (times[0], times[-1]) if times else (None, None)

    def total_bytes(self):
        return sum(e["bytes"] for e in self.entries.values())


class FetchError(Exception):
    pass


_slots = threading.BoundedSemaphore(MAX_PARALLEL)


def http_get(url, timeout=60):
    """GET with retries and backoff. Returns the body bytes."""
    last = None
    for attempt in range(RETRIES):
        if attempt:
            time.sleep(min(60, 2 ** attempt) + random.random())
        try:
            req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "*/*"})
            with _slots:
                with urllib.request.urlopen(req, timeout=timeout) as resp:
                    body = resp.read()
                    length = resp.headers.get("Content-Length")
                time.sleep(PAUSE)
            if length is not None and resp.headers.get("Content-Encoding") is None:
                if int(length) != len(body):
                    raise FetchError("short read: %d of %s bytes" % (len(body), length))
            return body
        except urllib.error.HTTPError as e:
            last = e
            # Policy denials and missing resources are final; do not hammer.
            if e.code in (400, 401, 403, 404, 405, 407, 410):
                raise FetchError("HTTP %d for %s" % (e.code, url)) from e
            log("  retry %d/%d after HTTP %d: %s" % (attempt + 1, RETRIES, e.code, url))
        # http.client.HTTPException covers a body cut off part-way
        # (IncompleteRead), which is not an OSError.
        except (urllib.error.URLError, http.client.HTTPException, TimeoutError, ConnectionError, FetchError, OSError) as e:
            last = e
            log("  retry %d/%d after %s: %s" % (attempt + 1, RETRIES, type(e).__name__, url))
    raise FetchError("giving up on %s: %r" % (url, last))


def is_json(body):
    json.loads(body.decode("utf-8"))
    return True


def is_sfnt(body):
    if len(body) < 1024 or body[:4] not in (b"\x00\x01\x00\x00", b"OTTO", b"true"):
        raise FetchError("not a TrueType/OpenType file")
    return True


def is_pdf(body):
    if not body.startswith(b"%PDF-") or len(body) < 10000:
        raise FetchError("not a PDF file")
    return True


def is_text(body):
    body.decode("utf-8")
    if len(body) < 1000:
        raise FetchError("unexpectedly short text")
    return True


def cached_get(manifest, file_path, url, validate):
    """Download url to file_path unless it is already there. Returns True if fetched."""
    known = manifest.get(file_path)
    if known and known["url"] != url:
        # Cached under another request (for example other fields): stale.
        known = None
        if os.path.exists(file_path):
            os.replace(file_path, file_path + ".stale")
    if os.path.exists(file_path) and os.path.getsize(file_path) > 0:
        if not known:
            # Present from an earlier run or put there by hand: keep it, but
            # make sure it is what it claims to be before recording it.
            with open(file_path, "rb") as f:
                validate(f.read())
            manifest.record(file_path, url, fetched_at=mtime_iso(file_path),
                            note="already present; time is the file's mtime")
        return False
    body = http_get(url)
    validate(body)
    os.makedirs(os.path.dirname(file_path), exist_ok=True)
    tmp = file_path + ".part"
    with open(tmp, "wb") as f:
        f.write(body)
    os.replace(tmp, file_path)
    if os.path.exists(file_path + ".stale"):
        os.remove(file_path + ".stale")
    manifest.record(file_path, url)
    return True


def page_url(page, mushaf, part=1):
    return ("%s/verses/by_page/%d?words=true&word_fields=%s&fields=%s&per_page=50&page=%d&mushaf=%d"
            % (API, page, WORD_FIELDS, VERSE_FIELDS, part, mushaf))


def fetch_api_page(paths, manifest, page, mushaf, base=None):
    """One mushaf page from the API, following pagination. Returns files fetched."""
    fetched = 0
    part = 1
    while True:
        path = paths.api_page(page, part, base)
        if cached_get(manifest, path, page_url(page, mushaf, part), is_json):
            fetched += 1
        with open(path, "r", encoding="utf-8") as f:
            nxt = json.load(f).get("pagination", {}).get("next_page")
        if not nxt:
            return fetched
        part = int(nxt)


def run_pool(label, workers, jobs):
    """jobs: list of (name, callable). Stops at the first hard failure."""
    done = 0
    fetched = 0
    t0 = time.time()
    with concurrent.futures.ThreadPoolExecutor(max_workers=min(workers, MAX_PARALLEL)) as pool:
        futures = {pool.submit(fn): name for name, fn in jobs}
        try:
            for fut in concurrent.futures.as_completed(futures):
                fetched += int(fut.result() or 0)
                done += 1
                if done % 50 == 0 or done == len(jobs):
                    log("  %s: %d/%d (%d downloaded, %.0fs)" % (label, done, len(jobs), fetched, time.time() - t0))
        except Exception:
            for f in futures:
                f.cancel()
            raise
    return fetched


def cmd_fetch(paths):
    api = Manifest(os.path.join(paths.api, "MANIFEST.json"), paths.api)
    log("quran.com API -> %s" % paths.api)
    cached_get(api, os.path.join(paths.api, "chapters.json"), API + "/chapters?language=en", is_json)
    cached_get(api, os.path.join(paths.api, "mushafs.json"), API + "/mushafs", is_json)
    cached_get(api, os.path.join(paths.api, "resources-translations.json"),
               API + "/resources/translations", is_json)
    cached_get(api, os.path.join(paths.api, "translation-%d.json" % QURAN_COM_PICKTHALL_ID),
               API + "/quran/translations/%d?fields=verse_key" % QURAN_COM_PICKTHALL_ID, is_json)
    jobs = [("page %d" % p, (lambda p=p: fetch_api_page(paths, api, p, API_MUSHAF_V1)))
            for p in range(1, PAGES + 1)]
    run_pool("api pages", API_WORKERS, jobs)

    log("Tanzil -> %s, %s" % (paths.tanzil, paths.tanzil_trans))
    tz = Manifest(os.path.join(paths.tanzil, "MANIFEST.json"), paths.tanzil)
    cached_get(tz, os.path.join(paths.tanzil, "quran-uthmani.txt"), TANZIL_UTHMANI_URL, is_text)
    tt = Manifest(os.path.join(paths.tanzil_trans, "MANIFEST.json"), paths.tanzil_trans)
    cached_get(tt, os.path.join(paths.tanzil_trans, PRIMARY_TRANSLATION + ".txt"),
               TANZIL_TRANS_URL.format(id=PRIMARY_TRANSLATION), is_text)

    log("reference mushaf PDF -> %s" % paths.reference)
    rm = Manifest(os.path.join(paths.reference, "MANIFEST.json"), paths.reference)
    cached_get(rm, os.path.join(paths.reference, "old_Madinah_mushaf.pdf"), REFERENCE_PDF_URL, is_pdf)


def cmd_fonts(paths):
    log("QPC V1 page fonts -> %s" % paths.fonts)
    os.makedirs(paths.fonts, exist_ok=True)
    manifest = Manifest(paths.fonts_manifest, paths.fonts)
    jobs = [("p%d" % p, (lambda p=p: cached_get(manifest, paths.font(p), FONT_URL.format(page=p), is_sfnt)))
            for p in range(1, PAGES + 1)]
    run_pool("fonts", FONT_WORKERS, jobs)

    log("open fonts -> %s" % paths.fonts_open)
    os.makedirs(paths.fonts_open, exist_ok=True)
    om = Manifest(paths.fonts_open_manifest, paths.fonts_open)
    jobs = [(f["file"], (lambda f=f: cached_get(om, os.path.join(paths.fonts_open, f["file"]), f["url"],
                                                is_text if f.get("text") else is_sfnt)))
            for f in OPEN_FONTS]
    run_pool("open fonts", 2, jobs)


# --------------------------------------------------------------------------
# Reading the cache
# --------------------------------------------------------------------------

def ro(path):
    con = sqlite3.connect("file:%s?mode=ro" % path.replace("?", "%3f").replace("#", "%23"), uri=True)
    return con


def load_layout(path):
    """[(page, line, type, centred, first, last, surah)] with '' turned into None."""
    con = ro(path)
    try:
        rows = con.execute(
            "SELECT page_number, line_number, line_type, is_centered, first_word_id, last_word_id, "
            "surah_number FROM pages ORDER BY page_number, line_number").fetchall()
        info = con.execute("SELECT name, number_of_pages, lines_per_page, font_name FROM info").fetchone()
    finally:
        con.close()

    def num(x):
        return None if x in ("", None) else int(x)

    out = [(int(p), int(l), str(t), int(c), num(f), num(la), num(s)) for p, l, t, c, f, la, s in rows]
    return out, info


def v1_v2_differing_pages(paths):
    if not (os.path.exists(paths.layout_v1) and os.path.exists(paths.layout_v2)):
        return []
    a, _ = load_layout(paths.layout_v1)
    b, _ = load_layout(paths.layout_v2)
    by = {}
    for tag, rows in (("a", a), ("b", b)):
        for r in rows:
            by.setdefault(r[0], {"a": [], "b": []})[tag].append(r[1:])
    return sorted(p for p, v in by.items() if v["a"] != v["b"])


def load_api_verses(paths, base=None, pages=None):
    """All verses from the cached by_page responses, as a dict keyed (surah, ayah)."""
    verses = {}
    for page in (pages or range(1, PAGES + 1)):
        part = 1
        while True:
            path = paths.api_page(page, part, base)
            with open(path, "r", encoding="utf-8") as f:
                doc = json.load(f)
            for v in doc["verses"]:
                s, a = (int(x) for x in v["verse_key"].split(":"))
                if (s, a) in verses:
                    raise SystemExit("verse %d:%d returned twice (page %d)" % (s, a, page))
                v["_fetched_from_page"] = page
                verses[(s, a)] = v
            nxt = doc.get("pagination", {}).get("next_page")
            if not nxt:
                break
            part = int(nxt)
    return verses


def parse_tanzil(path):
    """'surah|ayah|text' lines; '#' lines and blanks are the licence block."""
    out = {}
    header = []
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n").rstrip("\r")
            if line.startswith("﻿"):
                line = line[1:]
            if not line.strip():
                continue
            if line.startswith("#"):
                header.append(line)
                continue
            s, a, text = line.split("|", 2)
            out[(int(s), int(a))] = text
    return out, header


# Transcription slips in Tanzil's en.pickthall file. Each is applied only if
# Tanzil still has the first wording and the quran.com copy of the same
# translation (id 19) has the second; otherwise the build stops. The other
# places where the two copies differ are left as Tanzil has them and are
# listed by verify.
TRANSLATION_CORRECTIONS = {
    PRIMARY_TRANSLATION: {
        (2, 96): ("would be no means remove", "would by no means remove"),
        (5, 107): ("for them indeed we should be", "for then indeed we should be"),
        (31, 14): ("enjoined upon man concerning his partners", "enjoined upon man concerning his parents"),
    },
}


def load_quran_com_translation(paths, resource_id):
    path = os.path.join(paths.api, "translation-%d.json" % resource_id)
    if not os.path.exists(path):
        return None
    with open(path, "r", encoding="utf-8") as f:
        rows = json.load(f)["translations"]
    out = {}
    for t in rows:
        s, a = (int(x) for x in t["verse_key"].split(":"))
        out[(s, a)] = t["text"]
    return out


def load_translation(paths):
    """Tanzil's en.pickthall with the corrections above. Returns (texts, header, applied)."""
    trans, header = parse_tanzil(os.path.join(paths.tanzil_trans, PRIMARY_TRANSLATION + ".txt"))
    trans = {k: " ".join(v.split()) for k, v in trans.items()}
    witness = load_quran_com_translation(paths, QURAN_COM_PICKTHALL_ID)
    applied = []
    for key, (wrong, right) in sorted(TRANSLATION_CORRECTIONS[PRIMARY_TRANSLATION].items()):
        if witness is None:
            raise SystemExit("cannot check translation corrections: quran.com copy not fetched")
        if trans[key].count(wrong) != 1 or right not in witness.get(key, ""):
            raise SystemExit("translation correction for %d:%d no longer applies; review it" % key)
        trans[key] = trans[key].replace(wrong, right)
        applied.append({"at": "%d:%d" % key, "tanzil": wrong, "corrected": right})
    return trans, header, applied


# --------------------------------------------------------------------------
# Text folding for search. crates/quran-tty-data/src/fold.rs implements exactly the
# same table; a Rust test checks the two agree on every ayah.
# --------------------------------------------------------------------------

FOLD_DROP_RANGES = [
    (0x0610, 0x061A),  # honorifics and small high signs
    (0x0640, 0x0640),  # tatweel
    (0x064B, 0x065F),  # harakat, maddah, hamza above/below, subscript alef
    (0x0670, 0x0670),  # superscript (dagger) alef
    (0x06D6, 0x06ED),  # Quranic annotation: pause marks, small letters, ayah end, rub, sajdah
    (0x0898, 0x089F),  # Arabic Extended-B marks
    (0x08CA, 0x08FF),  # Arabic Extended-A marks (open tanween etc.)
    (0x200B, 0x200F),  # zero width space/joiners, direction marks
    (0x202A, 0x202E),  # bidi embedding controls
    (0x2060, 0x2069),  # word joiner, bidi isolates
    (0xFEFF, 0xFEFF),  # BOM
]
FOLD_MAP = {
    0x0622: 0x0627, 0x0623: 0x0627, 0x0625: 0x0627, 0x0671: 0x0627,  # alef forms -> alef
    0x0672: 0x0627, 0x0673: 0x0627, 0x0675: 0x0627,
    0x0624: 0x0648,  # waw with hamza -> waw
    0x0626: 0x064A,  # ya with hamza -> ya
    0x0649: 0x064A, 0x06CC: 0x064A,  # alef maqsura, Farsi ya -> ya
    0x0629: 0x0647,  # ta marbuta -> ha
    0x06A9: 0x0643,  # keheh -> kaf
}
FOLD_SPACES = {0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0xA0, 0x202F, 0x3000} | set(range(0x2000, 0x200B))


def _dropped(cp):
    for lo, hi in FOLD_DROP_RANGES:
        if lo <= cp <= hi:
            return True
    return False


def fold_arabic(text):
    out = []
    pending_space = False
    for ch in text:
        cp = ord(ch)
        if _dropped(cp):
            continue
        if cp in FOLD_SPACES:
            pending_space = True
            continue
        if pending_space and out:
            out.append(" ")
        pending_space = False
        out.append(chr(FOLD_MAP.get(cp, cp)))
    return "".join(out)


def fold_words(texts):
    """Fold each word, drop the ones that fold to nothing, join with one space."""
    return " ".join(f for f in (fold_arabic(t) for t in texts) if f)


def fold_latin(text):
    """Lower case, single spaces. Written character by character so that the
    Rust side (char::to_lowercase, same space set) gives the same string."""
    out = []
    pending_space = False
    for ch in text:
        if ord(ch) in FOLD_SPACES:
            pending_space = True
            continue
        if pending_space and out:
            out.append(" ")
        pending_space = False
        out.append(ch.lower())
    return "".join(out)


# quran.com writes surah names with a legacy romanisation (ĥ ţ ş đ and a
# trailing "á" for alef maqsura). Map it to the usual scholarly letters.
TRANSLIT_FIX = [("aá", "ā"), ("á", "ā"), ("Ĥ", "Ḥ"), ("ĥ", "ḥ"), ("Ţ", "Ṭ"), ("ţ", "ṭ"),
                ("Ş", "Ṣ"), ("ş", "ṣ"), ("Đ", "Ḍ"), ("đ", "ḍ")]


def fix_translit(name):
    for a, b in TRANSLIT_FIX:
        name = name.replace(a, b)
    return name


# --------------------------------------------------------------------------
# Build
# --------------------------------------------------------------------------

SCHEMA = """
CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE sources (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    provides    TEXT NOT NULL,
    url         TEXT NOT NULL,
    fetched_at  TEXT,            -- ISO-8601 UTC, earliest fetch
    fetched_to  TEXT,            -- latest fetch (same when it was a single file)
    files       INTEGER NOT NULL,
    bytes       INTEGER NOT NULL,
    sha256      TEXT,            -- of the file, when the source is a single file
    licence     TEXT NOT NULL,
    licence_url TEXT,
    bundled     INTEGER NOT NULL, -- 1 = content of this source is inside quran-tty.db
    note        TEXT
) WITHOUT ROWID;

CREATE TABLE mushaf (
    id             TEXT PRIMARY KEY,   -- 'qpc-v1'
    name           TEXT NOT NULL,      -- 'Madinah 1405H'
    source_name    TEXT NOT NULL,      -- name given by the layout database
    pages          INTEGER NOT NULL,
    lines_per_page INTEGER NOT NULL,
    words          INTEGER NOT NULL,
    font_pattern   TEXT NOT NULL,      -- relative to the fonts directory
    source_id      TEXT NOT NULL REFERENCES sources(id)
) WITHOUT ROWID;

CREATE TABLE surahs (
    number           INTEGER PRIMARY KEY,
    name_ar          TEXT NOT NULL,
    name_translit    TEXT NOT NULL,   -- 'Al-Fātiḥah'
    name_simple      TEXT NOT NULL,   -- ASCII, 'Al-Fatihah'
    name_complex     TEXT NOT NULL,   -- as the API gives it, 'Al-Fātiĥah'
    name_en          TEXT NOT NULL,   -- 'The Opener'
    ayah_count       INTEGER NOT NULL,
    revelation       TEXT NOT NULL CHECK (revelation IN ('meccan','medinan')),
    revelation_order INTEGER NOT NULL,
    bismillah_pre    INTEGER NOT NULL, -- 1 = a basmala line precedes ayah 1
    first_page       INTEGER NOT NULL, -- page of ayah 1
    last_page        INTEGER NOT NULL,
    title_page       INTEGER NOT NULL, -- page that carries the surah name band
    first_word_id    INTEGER NOT NULL,
    last_word_id     INTEGER NOT NULL
);

CREATE TABLE ayahs (
    id              INTEGER PRIMARY KEY,   -- 1..6236 in mushaf order
    surah           INTEGER NOT NULL REFERENCES surahs(number),
    ayah            INTEGER NOT NULL,
    text            TEXT NOT NULL,         -- Uthmani, no end marker
    text_imlaei     TEXT NOT NULL,         -- modern spelling, vocalised
    page            INTEGER NOT NULL,      -- page of the first word
    last_page       INTEGER NOT NULL,      -- page of the end marker
    juz             INTEGER NOT NULL,
    hizb            INTEGER NOT NULL,
    rub             INTEGER NOT NULL,      -- rub el hizb, 1..240
    sajdah          INTEGER,               -- 1..15 when the ayah has a prostration
    first_word_id   INTEGER NOT NULL,
    last_word_id    INTEGER NOT NULL,      -- the end marker
    transliteration TEXT,                  -- word transliterations joined
    fold_uthmani    TEXT NOT NULL,         -- search form of the Uthmani words
    fold_imlaei     TEXT NOT NULL,         -- search form of the imlaei words
    UNIQUE (surah, ayah)
);
CREATE INDEX ayahs_page ON ayahs(page);

CREATE TABLE words (
    id          INTEGER PRIMARY KEY,   -- layout word id, 1..83668
    surah       INTEGER NOT NULL,
    ayah        INTEGER NOT NULL,
    position    INTEGER NOT NULL,      -- 1-based inside the ayah
    kind        TEXT NOT NULL CHECK (kind IN ('word','end')),
    text        TEXT NOT NULL,         -- Unicode Uthmani (API text_uthmani)
    text_qpc    TEXT,                  -- KFGQPC Hafs Unicode encoding
    text_imlaei TEXT,                  -- modern spelling
    glyph       TEXT NOT NULL,         -- code_v1: draw with the page font
    page        INTEGER NOT NULL,
    line        INTEGER NOT NULL,
    gloss       TEXT,                  -- short English meaning
    translit    TEXT,
    UNIQUE (surah, ayah, position)
);
CREATE INDEX words_page ON words(page, line);

CREATE TABLE lines (
    page          INTEGER NOT NULL,
    line          INTEGER NOT NULL,      -- slot 1..15
    type          TEXT NOT NULL CHECK (type IN ('ayah','basmala','surah_name')),
    centered      INTEGER NOT NULL,
    first_word_id INTEGER,               -- NULL unless type = 'ayah'
    last_word_id  INTEGER,
    surah         INTEGER,               -- NULL unless type = 'surah_name'
    PRIMARY KEY (page, line)
) WITHOUT ROWID;

CREATE TABLE pages (
    page          INTEGER PRIMARY KEY,
    juz           INTEGER NOT NULL,      -- of the first ayah on the page
    hizb          INTEGER NOT NULL,
    rub           INTEGER NOT NULL,
    first_surah   INTEGER NOT NULL,      -- ayah of the first word on the page
    first_ayah    INTEGER NOT NULL,
    last_surah    INTEGER NOT NULL,      -- ayah of the last word on the page
    last_ayah     INTEGER NOT NULL,
    first_word_id INTEGER NOT NULL,
    last_word_id  INTEGER NOT NULL
);

CREATE TABLE translations (
    id         TEXT PRIMARY KEY,         -- 'en.pickthall'
    language   TEXT NOT NULL,            -- BCP 47
    name       TEXT NOT NULL,
    translator TEXT NOT NULL,
    year       INTEGER,
    direction  TEXT NOT NULL DEFAULT 'ltr',
    is_default INTEGER NOT NULL DEFAULT 0,
    licence    TEXT NOT NULL,
    source_id  TEXT NOT NULL REFERENCES sources(id)
) WITHOUT ROWID;

CREATE TABLE translation_texts (
    translation_id TEXT NOT NULL REFERENCES translations(id),
    surah          INTEGER NOT NULL,
    ayah           INTEGER NOT NULL,
    text           TEXT NOT NULL,
    text_folded    TEXT NOT NULL,        -- lower case, single spaces
    PRIMARY KEY (translation_id, surah, ayah)
) WITHOUT ROWID;
"""


def text_or_none(x):
    if x is None:
        return None
    x = " ".join(str(x).split())
    return x or None


# The quran.com API keeps "بَعْدَ مَا" as ONE word in three ayahs (it follows
# the Tanzil spelling "بَعْدَمَا"), while the Madinah mushaf, its page fonts and
# the QUL layout have TWO words there. Those three API words are split so that
# word ids line up with the layout (83665 + 3 = 83668). The gloss and
# transliteration of the two halves are the only study data written by hand:
# the API has "after what" / "baʿdamā" for the pair.
SPLIT_WORDS = {
    (2, 181, 3): (("after", "baʿda"), ("what", "mā")),
    (8, 6, 4): (("after", "baʿda"), ("what", "mā")),
    (13, 37, 8): (("after", "baʿda"), ("what", "mā")),
}
SPLIT_TEXT = ["بَعْدَ", "مَا"]

# In 38:24 the sajdah sign is printed at the start of the next line, in front
# of the ayah number, while the API attaches its glyph to the last word of the
# line above ("وَأَنَابَ ۩"). The glyph (not the text) is moved to the word that
# follows, so that each line draws what the printed line holds. Seen in the
# line-width test (page 454, lines 11 and 12) and confirmed against the old
# Madinah mushaf PDF of the DigitalKhatt project.
GLYPH_TO_NEXT_WORD = {(38, 24, 32): "\u06e9"}

# Word-level text_uthmani differs from the verse-level text (which is the one
# checked against Tanzil) by marks that record the tanween variant: U+06ED
# small low meem and U+06E2 small high meem. A word text is accepted from the
# API only if deleting those two marks gives exactly the verse-level token.
TANWEEN_VARIANT_MARKS = "ۭۢ"
STRAY_CONTROLS = "‎‏​﻿"


def _strip_variant(tok):
    return tok.replace("ۭ", "").replace("ۢ", "")


def _insertion_only(verse_tok, word_tok):
    """True if word_tok is verse_tok with only tanween-variant marks inserted."""
    i = 0
    for ch in word_tok:
        if i < len(verse_tok) and ch == verse_tok[i]:
            i += 1
        elif ch not in TANWEEN_VARIANT_MARKS:
            return False
    return i == len(verse_tok)


def _clean_tokens(text):
    for c in STRAY_CONTROLS:
        text = text.replace(c, "")
    return text.split()


def align_word_texts(key, verse_text, api_words, notes):
    """Give every API word its share of the verse-level tokens.

    Returns one list of tokens per API word (pause marks stay with the word
    they follow). Where the API's own word text is the verse token plus
    tanween-variant marks it is kept; anything else is replaced by the
    verse-level token(s) and recorded in notes.
    """
    vt = verse_text.split()
    pos = 0
    out = []
    for w in api_words:
        raw = w["text_uthmani"]
        toks = _clean_tokens(raw)
        n = len(toks)
        chosen = None
        for k in (n, n - 1, n + 1):
            if k < 1 or pos + k > len(vt):
                continue
            if "".join(_strip_variant(t) for t in toks) == "".join(_strip_variant(t) for t in vt[pos:pos + k]):
                chosen = k
                break
        if chosen is None:
            chosen = n
        seg = vt[pos:pos + chosen]
        if len(seg) != chosen:
            raise SystemExit("%d:%d: ran out of verse tokens at word %s" % (key[0], key[1], w["position"]))
        if chosen == n and all(_insertion_only(v, t) for v, t in zip(seg, toks)):
            out.append(toks)
            if " ".join(toks) != raw:
                notes.append({"at": "%d:%d:%d" % (key[0], key[1], w["position"]), "kind": "whitespace or control "
                              "character removed", "api": raw, "used": " ".join(toks)})
        else:
            out.append(seg)
            notes.append({"at": "%d:%d:%d" % (key[0], key[1], w["position"]),
                          "kind": "word text taken from the verse-level text", "api": raw, "used": " ".join(seg),
                          "same_when_folded": fold_arabic(raw) == fold_arabic(" ".join(seg))})
        pos += chosen
    if pos != len(vt):
        raise SystemExit("%d:%d: %d verse tokens left over after aligning words" % (key[0], key[1], len(vt) - pos))
    return out


ARABIC_INDIC = "٠١٢٣٤٥٦٧٨٩"


def arabic_number(n):
    return "".join(ARABIC_INDIC[int(d)] for d in str(n))


def collect(paths):
    """Read the whole cache into plain Python structures (no network).

    Word ids are the rank of the word in (surah, ayah, position) order after
    the three splits above; page and line come from the layout database, which
    is the authority for the page layout. What the API says about page and
    line is kept beside it (api_page, api_line) so verify can compare.
    """
    verses = load_api_verses(paths)
    with open(os.path.join(paths.api, "chapters.json"), "r", encoding="utf-8") as f:
        chapters = json.load(f)["chapters"]
    layout, layout_info = load_layout(paths.layout_v1)

    notes = {"word_text": [], "verse_text_trimmed": 0, "splits": [], "glyph_renumbered_pages": [],
             "layout_partition_problems": []}
    words = []
    ayahs = []
    wid = 0
    for n, (s, a) in enumerate(sorted(verses), 1):
        v = verses[(s, a)]
        verse_text = " ".join(v["text_uthmani"].split())
        if verse_text != v["text_uthmani"]:
            notes["verse_text_trimmed"] += 1
        vw = sorted(v["words"], key=lambda w: int(w["position"]))
        plain_api = [w for w in vw if w["char_type_name"] != "end"]
        tokens = align_word_texts((s, a), verse_text, plain_api, notes["word_text"])
        first = wid + 1
        position = 0
        for w in vw:
            ctype = w["char_type_name"]
            api_pos = int(w["position"])
            tr = w.get("translation") or {}
            tl = w.get("transliteration") or {}
            base = {
                "surah": s, "ayah": a, "kind": "end" if ctype == "end" else "word", "api_kind": ctype,
                "api_id": w["id"], "api_position": api_pos, "location": w.get("location"),
                "api_page": int(w["v1_page"]), "api_line": int(w["line_v1"]),
                "api_page_v2": int(w["v2_page"]), "api_line_v2": int(w["line_v2"]),
                "api_glyph": w["code_v1"],
            }
            if ctype == "end":
                parts = [dict(base, text=" ".join(w["text_uthmani"].split()), text_qpc=text_or_none(w.get("text_qpc_hafs")),
                              text_imlaei=text_or_none(w.get("text_imlaei")), glyph=w["code_v1"],
                              gloss=None, translit=None)]
            elif (s, a, api_pos) in SPLIT_WORDS:
                toks = tokens[plain_api.index(w)]
                qpc = (w.get("text_qpc_hafs") or "").split()
                iml = (w.get("text_imlaei") or "").split()
                codes = [c for c in w["code_v1"] if c != " "]
                if toks != SPLIT_TEXT or len(qpc) != 2 or len(iml) != 2 or len(codes) not in (1, 2):
                    raise SystemExit("%d:%d:%d is no longer the two-word form this script expects: %r"
                                     % (s, a, api_pos, w["text_uthmani"]))
                study = SPLIT_WORDS[(s, a, api_pos)]
                parts = []
                for i in range(2):
                    parts.append(dict(base, text=toks[i], text_qpc=qpc[i], text_imlaei=iml[i],
                                      glyph=codes[i] if i < len(codes) else None,
                                      gloss=study[i][0], translit=study[i][1], split_half=i + 1))
                notes["splits"].append({"at": "%d:%d:%d" % (s, a, api_pos), "api_text": w["text_uthmani"],
                                        "api_glyph_codes": ["U+%04X" % ord(c) for c in codes],
                                        "api_gloss": text_or_none(tr.get("text")),
                                        "api_translit": text_or_none(tl.get("text"))})
            else:
                parts = [dict(base, text=" ".join(tokens[plain_api.index(w)]),
                              text_qpc=text_or_none(w.get("text_qpc_hafs")),
                              text_imlaei=text_or_none(w.get("text_imlaei")), glyph=w["code_v1"],
                              gloss=text_or_none(tr.get("text")), translit=text_or_none(tl.get("text")))]
            for part in parts:
                wid += 1
                position += 1
                part["id"] = wid
                part["position"] = position
                words.append(part)
        mine = words[first - 1:wid]
        plain = [w for w in mine if w["kind"] == "word"]
        translit = " ".join(w["translit"] for w in plain if w["translit"]) or None
        ayahs.append({
            "id": n, "surah": s, "ayah": a, "text": verse_text,
            "text_imlaei": " ".join((v.get("text_imlaei") or "").split()),
            "api_page": int(v["v1_page"]),
            "juz": int(v["juz_number"]), "hizb": int(v["hizb_number"]),
            "rub": int(v["rub_el_hizb_number"]), "sajdah": v.get("sajdah_number"),
            "first_word_id": first, "last_word_id": wid, "transliteration": translit,
            "fold_uthmani": fold_words(w["text"] for w in plain),
            "fold_imlaei": fold_words((w["text_imlaei"] or "") for w in plain),
        })

    # Prostration ayahs: the mushaf prints the sign (U+06E9) at 15 places. The
    # API's sajdah_number knows 14 of them (not 22:77), so the column follows
    # the sign in the text and the API's numbers are only compared.
    marked = [a for a in ayahs if "\u06e9" in a["text"]]
    notes["sajdah"] = {
        "ayahs_with_sign": ["%d:%d" % (a["surah"], a["ayah"]) for a in marked],
        "api_sajdah_number_ayahs": ["%d:%d" % (a["surah"], a["ayah"]) for a in ayahs if a["sajdah"] is not None],
    }
    for a in ayahs:
        a["sajdah"] = None
    for i, a in enumerate(marked, 1):
        a["sajdah"] = i

    # Page and line of every word, from the layout database.
    expect = 1
    slot = {}
    for p, l, t, c, f, la, s in layout:
        if t != "ayah":
            continue
        if f != expect or la < f:
            notes["layout_partition_problems"].append("page %d line %d: range %s..%s, expected to start at %d"
                                                      % (p, l, f, la, expect))
        for i in range(f, la + 1):
            slot[i] = (p, l)
        expect = la + 1
    for w in words:
        w["page"], w["line"] = slot.get(w["id"], (None, None))
    if expect - 1 != len(words):
        notes["layout_partition_problems"].append("layout covers ids 1..%d, there are %d words" % (expect - 1, len(words)))
    for a in ayahs:
        a["page"] = words[a["first_word_id"] - 1]["page"]
        a["last_page"] = words[a["last_word_id"] - 1]["page"]

    notes["glyphs_moved_to_next_word"] = []
    for i, w in enumerate(words):
        sign = GLYPH_TO_NEXT_WORD.get((w["surah"], w["ayah"], w["position"]))
        if not sign:
            continue
        nxt = words[i + 1]
        codes = [c for c in w["glyph"] if c != " "]
        if not w["text"].endswith(sign) or len(codes) != 2 or (nxt["page"], nxt["line"]) == (w["page"], w["line"]):
            raise SystemExit("%d:%d:%d no longer looks like a word whose sign belongs to the next line"
                             % (w["surah"], w["ayah"], w["position"]))
        w["glyph"], nxt["glyph"] = codes[0], codes[1] + nxt["glyph"]
        notes["glyphs_moved_to_next_word"].append({
            "from": "%d:%d:%d" % (w["surah"], w["ayah"], w["position"]), "from_line": [w["page"], w["line"]],
            "to": "%d:%d:%d" % (nxt["surah"], nxt["ayah"], nxt["position"]), "to_line": [nxt["page"], nxt["line"]],
            "glyph": "U+%04X" % ord(codes[1]), "sign": "U+%04X" % ord(sign)})

    # Glyph codes. On every page the API's codes are the first n entries of one
    # fixed sequence (U+FB51.., with one gap). A split half that the API gave
    # no code of its own means every later code on that page is one step
    # behind the font, so that page is renumbered from the sequence.
    seq = sorted(set(ord(c) for w in words for c in (w["api_glyph"] or "") if c != " "))
    by_page = {}
    for w in words:
        by_page.setdefault(w["page"], []).append(w)
    notes["glyph_sequence"] = ["U+%04X" % seq[0], "U+%04X" % seq[-1], len(seq)]
    notes["glyph_sequence_mismatch_pages"] = []
    for p in sorted(k for k in by_page if k is not None):
        ws = by_page[p]
        if any(w["glyph"] is None for w in ws):
            k = 0
            changed = 0
            for w in ws:
                if w["glyph"] is None:
                    new = chr(seq[k])
                    k += 1
                else:
                    new = ""
                    for ch in w["glyph"]:
                        if ch == " ":
                            new += " "
                        else:
                            new += chr(seq[k])
                            k += 1
                if new != w["glyph"]:
                    changed += 1
                w["glyph"] = new
            notes["glyph_renumbered_pages"].append({"page": p, "words_changed": changed, "glyphs": k})
        else:
            got = [ord(c) for w in ws for c in w["glyph"] if c != " "]
            if got != seq[:len(got)]:
                notes["glyph_sequence_mismatch_pages"].append(p)
    return {"verses": verses, "chapters": chapters, "layout": layout, "layout_info": layout_info,
            "words": words, "ayahs": ayahs, "notes": notes}


def source_rows(paths):
    """Rows for the sources table, from the manifests on disk."""
    rows = []

    def manifest_stats(path, base):
        m = Manifest(path, base)
        lo, hi = m.fetch_span()
        return m, lo, hi, len(m.entries), m.total_bytes()

    # 1. layout
    lp = paths.layout_v1
    rows.append(dict(
        id="qul-layout-qpc-v1", title="QUL mushaf layout: QPC V1, 15 lines (Madinah 1405H print)",
        provides="lines: which word ids sit on which line of which page, line types, centring",
        url="https://qul.tarteel.ai/resources/mushaf-layout (copy from "
            "https://github.com/blueheron786/quranic-universal-library-mushaf-layouts, "
            "commit 5fe1704df9630ec9ed523c34a289ad920a99989e)",
        fetched_at=mtime_iso(lp), fetched_to=mtime_iso(lp), files=1, bytes=os.path.getsize(lp),
        sha256=sha256_file(lp),
        licence="No licence file in the mirror repository. QUL (Tarteel) publishes the layouts for "
                "free use in Quran apps; QUL's own code is MIT. Treat as: free to use, attribution "
                "to QUL/Tarteel, terms not formally stated.",
        licence_url="https://qul.tarteel.ai/", bundled=1,
        note="Fetched by the project lead before this script ran; the date is the file's mtime."))

    # 2. API
    m, lo, hi, n, b = manifest_stats(os.path.join(paths.api, "MANIFEST.json"), paths.api)
    rows.append(dict(
        id="quran-com-api", title="Quran.com API v4 (Quran Foundation)",
        provides="words (Uthmani text, QPC Hafs text, imlaei text, code_v1 glyph, page, line, "
                 "English gloss, transliteration), ayah text and juz/hizb/rub/sajdah, surah metadata",
        url=API + "/verses/by_page/{1..604}?words=true&word_fields=" + WORD_FIELDS + "&fields="
            + VERSE_FIELDS + "&per_page=50&mushaf=%d ; " % API_MUSHAF_V1 + API + "/chapters?language=en",
        fetched_at=lo, fetched_to=hi, files=n, bytes=b, sha256=None,
        licence="The API states no licence for its content, so the status of each part is inferred: "
                "the verse-level text_uthmani is the Tanzil Uthmani text (all 6236 ayahs equal once "
                "Tanzil's basmala prefix and the rub-el-hizb sign are set aside), which Tanzil licenses "
                "CC BY 3.0, verbatim copies, with attribution and a link to tanzil.net; the "
                "word-by-word English gloss and transliteration appear to derive from the Quranic "
                "Arabic Corpus (corpus.quran.com, GNU GPL); glyph codes describe the King Fahd "
                "Complex V1 page fonts. UNCLEAR: no explicit grant covers redistribution of the "
                "word-by-word data.",
        licence_url="https://api-docs.quran.foundation/", bundled=1,
        note="Only the explicit per-print word fields are used (v1_page, line_v1, code_v1). The mushaf= "
             "parameter (sent as %d, 'QCF V1') and the generic page_number/line_number fields are not "
             "relied on. Page and line of each word are taken from the QUL layout; three API words are "
             "split in two and the glyph codes of page 254 are renumbered (see docs/DATA.md)."
             % API_MUSHAF_V1))

    # 3. translation
    tp = os.path.join(paths.tanzil_trans, PRIMARY_TRANSLATION + ".txt")
    m, lo, hi, n, b = manifest_stats(os.path.join(paths.tanzil_trans, "MANIFEST.json"), paths.tanzil_trans)
    rows.append(dict(
        id="tanzil-en-pickthall",
        title="The Meaning of the Glorious Koran, Mohammed Marmaduke Pickthall (1930), Tanzil edition",
        provides="English translation en.pickthall, one text per ayah",
        url=TANZIL_TRANS_URL.format(id=PRIMARY_TRANSLATION),
        fetched_at=lo, fetched_to=hi, files=n, bytes=b, sha256=sha256_file(tp),
        licence="Public domain: first published in 1930 (Alfred A. Knopf); the translator died in "
                "1936, so copyright expired in life+70 countries at the end of 2006, and the 95-year "
                "US term for works published in 1930 ended on 1 January 2026. Tanzil's page asks "
                "that the translation files it hosts be used for non-commercial purposes unless the "
                "translator or publisher permits otherwise; Tanzil is credited as the source of the file.",
        licence_url="https://tanzil.net/trans/", bundled=1,
        note="Tanzil file dated 4 September 2010. Compared with quran.com translation id %d: the two "
             "copies differ in 6 ayahs; three transcription slips in the Tanzil file are corrected "
             "(2:96, 5:107, 31:14), the other three readings are left as Tanzil has them (4:1, 64:13, "
             "114:3). The circulating e-text is not a letter-exact copy of the 1930 print."
             % QURAN_COM_PICKTHALL_ID))

    # 4. Tanzil Arabic (verification only)
    zp = os.path.join(paths.tanzil, "quran-uthmani.txt")
    if os.path.exists(zp):
        m, lo, hi, n, b = manifest_stats(os.path.join(paths.tanzil, "MANIFEST.json"), paths.tanzil)
        rows.append(dict(
            id="tanzil-quran-uthmani", title="Tanzil Quran Text (Uthmani, version 1.1)",
            provides="independent Arabic text used only to verify the ayah text",
            url=TANZIL_UTHMANI_URL, fetched_at=lo, fetched_to=hi, files=n, bytes=b,
            sha256=sha256_file(zp),
            licence="Creative Commons Attribution 3.0; verbatim copies only, source must be "
                    "indicated with a link to tanzil.net.",
            licence_url="https://tanzil.net/docs/text_license", bundled=0,
            note="Not copied into quran-tty.db; kept in data/raw for verification."))

    rp = os.path.join(paths.reference, "old_Madinah_mushaf.pdf")
    if os.path.exists(rp):
        m, lo, hi, n, b = manifest_stats(os.path.join(paths.reference, "MANIFEST.json"), paths.reference)
        rows.append(dict(
            id="digitalkhatt-old-madinah-pdf", title="Old Madinah Mushaf, experimental digital mushaf (DigitalKhatt)",
            provides="reference pictures of the 1405H page layout, used by eye to confirm the line breaks "
                     "where the API and the layout disagree (pages 177, 254, 443 and 454)",
            url=REFERENCE_PDF_URL, fetched_at=lo, fetched_to=hi, files=n, bytes=b, sha256=sha256_file(rp),
            licence="Part of the DigitalKhatt oldmadinafont repository (font software under SIL OFL 1.1); "
                    "no separate licence is stated for the PDF. Used for reference only.",
            licence_url="https://github.com/DigitalKhatt/oldmadinafont", bundled=0,
            note="PDF page N+1 shows mushaf page N."))

    # 5. fonts
    if os.path.exists(paths.fonts_manifest):
        m, lo, hi, n, b = manifest_stats(paths.fonts_manifest, paths.fonts)
        rows.append(dict(
            id="qpc-v1-fonts", title="QPC V1 page fonts (King Fahd Glorious Quran Printing Complex)",
            provides="data/fonts/qpc-v1/p{1..604}.ttf, one font per mushaf page, one glyph per word",
            url=FONT_URL.format(page="{1..604}"), fetched_at=lo, fetched_to=hi, files=n, bytes=b,
            sha256=None,
            licence="Proprietary: the fonts belong to the King Fahd Glorious Quran Printing "
                    "Complex, Madinah. No licence text ships with the files; the Complex and QUL "
                    "distribute them for displaying the Quran. Not open source: do not modify, "
                    "subset or relicense. Never committed to git; kept byte-for-byte as downloaded.",
            licence_url="https://qul.tarteel.ai/resources/font", bundled=0,
            note="Served by QUL (Tarteel) CDN. Pages 1, 2, 3 and 604 were fetched by the project "
                 "lead before this script ran."))

    # 6. open fonts
    if os.path.exists(paths.fonts_open_manifest):
        om = Manifest(paths.fonts_open_manifest, paths.fonts_open)
        for f in OPEN_FONTS:
            e = om.entries.get(f["file"])
            if not e or f.get("text"):
                continue
            rows.append(dict(
                id="font-" + os.path.splitext(f["file"])[0] + "-" + f["file"].rsplit(".", 1)[1],
                title=f["title"], provides="data/fonts/open/" + f["file"], url=f["url"],
                fetched_at=e["fetched_at"], fetched_to=e["fetched_at"], files=1, bytes=e["bytes"],
                sha256=e["sha256"], licence=f["licence"], licence_url="https://openfontlicense.org/",
                bundled=0, note=f["note"]))
    return rows


def cmd_build(paths):
    t0 = time.time()
    d = collect(paths)
    words, ayahs, chapters, layout = d["words"], d["ayahs"], d["chapters"], d["layout"]

    # Hard preconditions: refuse to write a database that is structurally wrong.
    problems = structural_problems(d)
    if problems:
        for p in problems[:40]:
            log("BUILD CHECK FAILED: " + p)
        raise SystemExit("refusing to build: %d structural problems" % len(problems))

    trans, _trans_header, corrections = load_translation(paths)
    if sorted(trans) != [(a["surah"], a["ayah"]) for a in ayahs]:
        raise SystemExit("translation does not cover exactly the 6236 ayahs")

    tmp = paths.db + ".tmp"
    for p in (tmp, tmp + "-journal"):
        if os.path.exists(p):
            os.remove(p)
    con = sqlite3.connect(tmp)
    con.execute("PRAGMA page_size = 4096")
    con.execute("PRAGMA journal_mode = OFF")
    con.execute("PRAGMA synchronous = OFF")
    con.executescript(SCHEMA)
    con.execute("PRAGMA application_id = %d" % APPLICATION_ID)
    con.execute("PRAGMA user_version = %d" % SCHEMA_VERSION)

    srcs = source_rows(paths)
    con.executemany(
        "INSERT INTO sources VALUES (:id,:title,:provides,:url,:fetched_at,:fetched_to,:files,:bytes,"
        ":sha256,:licence,:licence_url,:bundled,:note)", srcs)

    name, npages, nlines, _font = d["layout_info"]
    con.execute("INSERT INTO mushaf VALUES (?,?,?,?,?,?,?,?)",
                ("qpc-v1", "Madinah 1405H", name, int(npages), int(nlines), len(words),
                 "qpc-v1/p{page}.ttf", "qul-layout-qpc-v1"))

    con.executemany(
        "INSERT INTO words VALUES (:id,:surah,:ayah,:position,:kind,:text,:text_qpc,:text_imlaei,"
        ":glyph,:page,:line,:gloss,:translit)", words)
    con.executemany(
        "INSERT INTO ayahs VALUES (:id,:surah,:ayah,:text,:text_imlaei,:page,:last_page,:juz,:hizb,"
        ":rub,:sajdah,:first_word_id,:last_word_id,:transliteration,:fold_uthmani,:fold_imlaei)", ayahs)

    type_map = {"ayah": "ayah", "basmallah": "basmala", "surah_name": "surah_name"}
    con.executemany("INSERT INTO lines VALUES (?,?,?,?,?,?,?)",
                    [(p, l, type_map[t], c, f, la, s) for p, l, t, c, f, la, s in layout])

    title_page = {s: p for p, l, t, c, f, la, s in layout if t == "surah_name"}
    by_surah = {}
    for a in ayahs:
        by_surah.setdefault(a["surah"], []).append(a)
    for c in chapters:
        n = int(c["id"])
        mine = by_surah[n]
        con.execute(
            "INSERT INTO surahs VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (n, c["name_arabic"], fix_translit(c["name_complex"]), c["name_simple"], c["name_complex"],
             c["translated_name"]["name"], int(c["verses_count"]),
             "meccan" if c["revelation_place"] == "makkah" else "medinan",
             int(c["revelation_order"]), 1 if c["bismillah_pre"] else 0,
             mine[0]["page"], mine[-1]["last_page"], title_page[n],
             mine[0]["first_word_id"], mine[-1]["last_word_id"]))

    ayah_of = {(a["surah"], a["ayah"]): a for a in ayahs}
    page_words = {}
    for w in words:
        page_words.setdefault(w["page"], []).append(w)
    for p in sorted(page_words):
        ws = page_words[p]
        first, last = ws[0], ws[-1]
        a = ayah_of[(first["surah"], first["ayah"])]
        con.execute("INSERT INTO pages VALUES (?,?,?,?,?,?,?,?,?,?)",
                    (p, a["juz"], a["hizb"], a["rub"], first["surah"], first["ayah"],
                     last["surah"], last["ayah"], first["id"], last["id"]))

    con.execute("INSERT INTO translations VALUES (?,?,?,?,?,?,?,?,?)",
                (PRIMARY_TRANSLATION, "en", "Pickthall", "Mohammed Marmaduke William Pickthall", 1930,
                 "ltr", 1, "Public domain (published 1930; translator died 1936)", "tanzil-en-pickthall"))
    con.executemany("INSERT INTO translation_texts VALUES (?,?,?,?,?)",
                    [(PRIMARY_TRANSLATION, s, a, t.strip(), fold_latin(t)) for (s, a), t in sorted(trans.items())])

    meta = {
        "schema_version": str(SCHEMA_VERSION),
        "built_at": utcnow(),
        "generator": "scripts/build_db.py",
        "mushaf": "qpc-v1",
        "default_translation": PRIMARY_TRANSLATION,
        "api_mushaf_id": str(API_MUSHAF_V1),
        "fold_version": "1",
        "repairs": json.dumps({
            "words_split_in_two": d["notes"]["splits"],
            "glyph_pages_renumbered": d["notes"]["glyph_renumbered_pages"],
            "glyphs_moved_to_next_word": d["notes"]["glyphs_moved_to_next_word"],
            "translation_corrections": {PRIMARY_TRANSLATION: corrections},
        }, ensure_ascii=False),
        "counts": json.dumps({"surahs": len(chapters), "ayahs": len(ayahs), "words": len(words),
                              "pages": len(page_words), "lines": len(layout)}),
    }
    con.executemany("INSERT INTO meta VALUES (?,?)", sorted(meta.items()))
    con.commit()
    con.execute("ANALYZE")
    con.commit()
    con.execute("VACUUM")
    con.close()
    os.replace(tmp, paths.db)
    write_sources_md(paths, srcs)
    log("built %s (%.1f MB) in %.1fs" % (paths.db, os.path.getsize(paths.db) / 1e6, time.time() - t0))


def write_sources_md(paths, srcs):
    lines = ["# Data sources and licences", "",
             "Generated by `scripts/build_db.py build` on %s. Do not edit by hand." % utcnow(), "",
             "Everything under `data/` is fetched or generated and is not committed to git.",
             "The same table is stored inside `data/quran-tty.db` (table `sources`).", ""]
    for s in srcs:
        lines += ["## %s" % s["title"], "",
                  "- id: `%s`" % s["id"],
                  "- provides: %s" % s["provides"],
                  "- url: %s" % s["url"],
                  "- fetched: %s%s" % (s["fetched_at"], "" if s["fetched_to"] == s["fetched_at"]
                                      else " to %s" % s["fetched_to"]),
                  "- size: %d file(s), %d bytes%s" % (s["files"], s["bytes"],
                                                     ", sha256 `%s`" % s["sha256"] if s["sha256"] else ""),
                  "- inside quran-tty.db: %s" % ("yes" if s["bundled"] else "no"),
                  "- licence: %s" % s["licence"]]
        if s["licence_url"]:
            lines.append("- licence reference: %s" % s["licence_url"])
        if s["note"]:
            lines.append("- note: %s" % s["note"])
        lines.append("")
    with open(paths.sources_md, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


# --------------------------------------------------------------------------
# Verification
# --------------------------------------------------------------------------

def structural_problems(d):
    """Checks that must hold before a database is written. Returns a list of strings."""
    out = []
    words, ayahs, chapters, notes = d["words"], d["ayahs"], d["chapters"], d["notes"]
    out += notes["layout_partition_problems"]
    if notes["glyph_sequence_mismatch_pages"]:
        out.append("glyph codes are not the expected sequence on pages %s" % notes["glyph_sequence_mismatch_pages"])
    if len(chapters) != SURAHS:
        out.append("chapters: %d, expected %d" % (len(chapters), SURAHS))
    if len(ayahs) != AYAHS:
        out.append("ayahs: %d, expected %d" % (len(ayahs), AYAHS))
    counts = {}
    last = {}
    for a in ayahs:
        counts[a["surah"]] = counts.get(a["surah"], 0) + 1
        last[a["surah"]] = max(last.get(a["surah"], 0), a["ayah"])
    for c in chapters:
        n = int(c["id"])
        if counts.get(n) != int(c["verses_count"]):
            out.append("surah %d: %s ayahs fetched, chapters says %s" % (n, counts.get(n), c["verses_count"]))
        if last.get(n) != counts.get(n):
            out.append("surah %d: ayah numbers not contiguous" % n)
    if len(words) != WORDS:
        out.append("words: %d, expected %d" % (len(words), WORDS))
    if len(notes["sajdah"]["ayahs_with_sign"]) != 15:
        out.append("expected 15 ayahs with a sajdah sign, found %d" % len(notes["sajdah"]["ayahs_with_sign"]))
    if not set(notes["sajdah"]["api_sajdah_number_ayahs"]) <= set(notes["sajdah"]["ayahs_with_sign"]):
        out.append("the API marks a sajdah where the text has no sign")
    pos = {}
    for w in words:
        key = (w["surah"], w["ayah"])
        pos[key] = pos.get(key, 0) + 1
        if w["position"] != pos[key]:
            out.append("word %d:%d position %d is not contiguous" % (w["surah"], w["ayah"], w["position"]))
        loc = "%d:%d:%d" % (w["surah"], w["ayah"], w["api_position"])
        if w["location"] and w["location"] != loc:
            out.append("word location %s disagrees with %s" % (w["location"], loc))
        if not w["glyph"] or not w["text"]:
            out.append("word id %d has empty text or glyph" % w["id"])
        if w["page"] is None:
            out.append("word id %d is on no layout line" % w["id"])
        if w["api_kind"] not in ("word", "end"):
            out.append("word id %d has unexpected kind %r" % (w["id"], w["api_kind"]))
    for a in ayahs:
        ws = words[a["first_word_id"] - 1:a["last_word_id"]]
        kinds = [w["kind"] for w in ws]
        if kinds[-1] != "end" or "end" in kinds[:-1]:
            out.append("%d:%d: end marker is not exactly the last word" % (a["surah"], a["ayah"]))
        elif ws[-1]["text"] != arabic_number(a["ayah"]):
            out.append("%d:%d: end marker reads %r" % (a["surah"], a["ayah"], ws[-1]["text"]))
    return out


def line_mismatches(words, layout, page_key="page", line_key="line"):
    """Group words by (page, line) and compare with the layout's ayah lines."""
    groups = {}
    for w in words:
        groups.setdefault((w[page_key], w[line_key]), []).append(w["id"])
    mism = []
    seen = set()
    n_ayah_lines = 0
    for p, l, t, c, f, la, s in layout:
        if t != "ayah":
            if (p, l) in groups:
                mism.append({"page": p, "line": l, "why": "words on a %s line" % t})
            continue
        n_ayah_lines += 1
        seen.add((p, l))
        ids = groups.get((p, l))
        if not ids:
            mism.append({"page": p, "line": l, "why": "no words", "layout": [f, la]})
            continue
        contiguous = ids == list(range(ids[0], ids[-1] + 1))
        if not contiguous or ids[0] != f or ids[-1] != la:
            mism.append({"page": p, "line": l, "why": "range differs", "layout": [f, la],
                         "words": [min(ids), max(ids)], "contiguous": contiguous})
    for key in sorted(set(groups) - seen):
        mism.append({"page": key[0], "line": key[1], "why": "line not in layout"})
    return mism, n_ayah_lines


# --- minimal sfnt reader (cmap, loca, hmtx), standard library only --------

def sfnt_tables(data):
    num = struct.unpack(">H", data[4:6])[0]
    tables = {}
    for i in range(num):
        tag, _chk, off, length = struct.unpack(">4sIII", data[12 + 16 * i:28 + 16 * i])
        tables[tag.decode("latin-1")] = (off, length)
    return tables


def parse_cmap(data, tables):
    """Union of every Unicode cmap subtable: {codepoint: glyph id}."""
    off, _ = tables["cmap"]
    n = struct.unpack(">H", data[off + 2:off + 4])[0]
    mapping = {}
    for i in range(n):
        plat, enc, sub = struct.unpack(">HHI", data[off + 4 + 8 * i:off + 12 + 8 * i])
        if not (plat == 0 or (plat == 3 and enc in (0, 1, 10))):
            continue
        s = off + sub
        fmt = struct.unpack(">H", data[s:s + 2])[0]
        if fmt == 4:
            segx2 = struct.unpack(">H", data[s + 6:s + 8])[0]
            seg = segx2 // 2
            ends = struct.unpack(">%dH" % seg, data[s + 14:s + 14 + segx2])
            p = s + 16 + segx2
            starts = struct.unpack(">%dH" % seg, data[p:p + segx2])
            p += segx2
            deltas = struct.unpack(">%dh" % seg, data[p:p + segx2])
            p += segx2
            ro_pos = p
            ranges = struct.unpack(">%dH" % seg, data[p:p + segx2])
            for k in range(seg):
                for cp in range(starts[k], ends[k] + 1):
                    if cp == 0xFFFF:
                        continue
                    if ranges[k] == 0:
                        gid = (cp + deltas[k]) & 0xFFFF
                    else:
                        g = ro_pos + 2 * k + ranges[k] + 2 * (cp - starts[k])
                        gid = struct.unpack(">H", data[g:g + 2])[0]
                        if gid:
                            gid = (gid + deltas[k]) & 0xFFFF
                    if gid:
                        mapping.setdefault(cp, gid)
        elif fmt == 12:
            ng = struct.unpack(">I", data[s + 12:s + 16])[0]
            for k in range(ng):
                a, b, g = struct.unpack(">III", data[s + 16 + 12 * k:s + 28 + 12 * k])
                for cp in range(a, b + 1):
                    if g + cp - a:
                        mapping.setdefault(cp, g + cp - a)
        elif fmt == 6:
            first, cnt = struct.unpack(">HH", data[s + 6:s + 10])
            gids = struct.unpack(">%dH" % cnt, data[s + 10:s + 10 + 2 * cnt])
            for k, g in enumerate(gids):
                if g:
                    mapping.setdefault(first + k, g)
        elif fmt == 0:
            for cp, g in enumerate(data[s + 6:s + 262]):
                if g:
                    mapping.setdefault(cp, g)
    return mapping


def glyph_sizes(data, tables):
    """[outline byte length per glyph id] from loca, or None for CFF fonts."""
    if "loca" not in tables or "head" not in tables or "maxp" not in tables:
        return None
    hoff, _ = tables["head"]
    long_fmt = struct.unpack(">h", data[hoff + 50:hoff + 52])[0]
    moff, _ = tables["maxp"]
    n = struct.unpack(">H", data[moff + 4:moff + 6])[0]
    loff, _ = tables["loca"]
    if long_fmt:
        offs = struct.unpack(">%dI" % (n + 1), data[loff:loff + 4 * (n + 1)])
    else:
        offs = [2 * x for x in struct.unpack(">%dH" % (n + 1), data[loff:loff + 2 * (n + 1)])]
    return [offs[g + 1] - offs[g] for g in range(n)]


def glyph_advances(data, tables):
    """[advance width per glyph id] from hhea + hmtx."""
    hoff, _ = tables["hhea"]
    nh = struct.unpack(">H", data[hoff + 34:hoff + 36])[0]
    moff, _ = tables["maxp"]
    n = struct.unpack(">H", data[moff + 4:moff + 6])[0]
    off, _ = tables["hmtx"]
    adv = [struct.unpack(">H", data[off + 4 * i:off + 4 * i + 2])[0] for i in range(nh)]
    adv += [adv[-1]] * (n - nh)
    return adv


def check_fonts(paths, words, layout, glyph_key="glyph", width_tolerance=0.033):
    """Every word of page N must have a non-empty glyph in pN.ttf, and the
    glyphs of every justified line must add up to the same width.

    The second test is what catches a wrong word-to-glyph or word-to-line
    assignment: a page font is cut so that each full line of the printed page
    fills the text width, so if a word sat on the wrong line, or the codes
    were shifted along by one, the line sums would stop agreeing.
    """
    by_page = {}
    for w in words:
        by_page.setdefault(w["page"], []).append(w)
    centred = {(p, l): c for p, l, t, c, f, la, s in layout}
    missing_fonts, missing, empty, uneven = [], [], [], []
    checked = spaces = lines_measured = 0
    worst = 0.0
    spreads = []
    for p in range(1, PAGES + 1):
        fp = paths.font(p)
        if not os.path.exists(fp):
            missing_fonts.append(p)
            continue
        with open(fp, "rb") as f:
            data = f.read()
        tables = sfnt_tables(data)
        cmap = parse_cmap(data, tables)
        sizes = glyph_sizes(data, tables)
        adv = glyph_advances(data, tables)
        sums = {}
        for w in by_page.get(p, []):
            for ch in w[glyph_key]:
                gid = cmap.get(ord(ch))
                rec = {"page": p, "word_id": w["id"], "at": "%d:%d:%d" % (w["surah"], w["ayah"], w["position"]),
                       "codepoint": "U+%04X" % ord(ch)}
                if ch == " ":
                    spaces += 1
                    if not gid:
                        missing.append(rec)
                    else:
                        sums[w["line"]] = sums.get(w["line"], 0) + adv[gid]
                    continue
                checked += 1
                if not gid:
                    missing.append(rec)
                    continue
                if sizes is not None and sizes[gid] <= 0:
                    empty.append(rec)
                sums[w["line"]] = sums.get(w["line"], 0) + adv[gid]
        full = sorted(v for l, v in sums.items() if not centred.get((p, l)))
        if len(full) >= 3:
            median = full[len(full) // 2]
            for l, v in sorted(sums.items()):
                if centred.get((p, l)):
                    continue
                lines_measured += 1
                dev = (v - median) / median
                worst = max(worst, abs(dev))
                if abs(dev) > width_tolerance:
                    uneven.append({"page": p, "line": l, "sum": v, "page_median": median,
                                   "deviation_percent": round(100 * dev, 2)})
            spreads.append((full[-1] - full[0]) / median)
    spreads.sort()
    return {"fonts_present": PAGES - len(missing_fonts), "fonts_missing": missing_fonts,
            "glyphs_checked": checked, "space_characters_in_glyph_strings": spaces,
            "glyphs_missing": missing, "glyphs_empty_outline": empty,
            "justified_lines_measured": lines_measured, "width_tolerance_percent": 100 * width_tolerance,
            "lines_outside_tolerance": uneven,
            "worst_line_deviation_percent": round(100 * worst, 2),
            "median_page_spread_percent": round(100 * spreads[len(spreads) // 2], 2) if spreads else None,
            "max_page_spread_percent": round(100 * spreads[-1], 2) if spreads else None}


# --- comparison with the Tanzil Uthmani text ------------------------------

# Tanzil prints the basmala in front of ayah 1 of every surah but 1 and 9;
# its wording is taken from Tanzil's own 1:1 rather than typed here.


def _one_space(s):
    return " ".join(s.split())


def drop_page_signs(s):
    # Rub-el-hizb (U+06DE) and sajdah (U+06E9) signs are page furniture, not
    # text; a source may carry them or not. Drop them and the space they leave.
    return _one_space(s.replace("۞", " ").replace("۩", " "))


def compare_with_tanzil(paths, ayahs):
    """Ayah text against Tanzil Uthmani 1.1, which is an independent edition.

    Steps, each counted separately:
      exact                  byte-for-byte equal
      after_basmala_strip    Tanzil prints the basmala in front of ayah 1 of
                             every surah except 1 and 9; it is removed
      after_sign_removal     additionally U+06DE / U+06E9 removed on both sides
    Anything else is listed as different.
    """
    path = os.path.join(paths.tanzil, "quran-uthmani.txt")
    tz, header = parse_tanzil(path)
    basmala = tz[(1, 1)]
    nb = len(basmala.split(" "))
    ours_all = "".join(a["text"] for a in ayahs)
    theirs_all = "".join(tz.values())
    res = {"basmala_prefix_variants": [],
           "sign_counts": {"ours U+06DE": ours_all.count("\u06de"), "ours U+06E9": ours_all.count("\u06e9"),
                           "tanzil U+06DE": theirs_all.count("\u06de"), "tanzil U+06E9": theirs_all.count("\u06e9")},
           "tanzil_ayahs": len(tz), "exact": 0, "after_basmala_strip": 0, "after_sign_removal": 0,
           "different": [], "licence_block_lines": len(header)}
    per = {}
    for a in ayahs:
        key = (a["surah"], a["ayah"])
        ours = a["text"]
        theirs = tz.get(key)
        if theirs is None:
            res["different"].append({"at": "%d:%d" % key, "why": "missing in Tanzil"})
            per[key] = ("MISSING", None)
            continue
        status = None
        if ours == theirs:
            status = "exact"
        else:
            t2 = theirs
            toks = t2.split(" ")
            if a["ayah"] == 1 and a["surah"] not in (1, 9) and len(toks) > nb \
                    and fold_arabic(" ".join(toks[:nb])) == fold_arabic(basmala):
                # (surahs 95 and 97 carry a shadda on the first letter of the
                # basmala in Tanzil, hence the folded comparison of the prefix)
                t2 = " ".join(toks[nb:])
                if " ".join(toks[:nb]) != basmala:
                    res["basmala_prefix_variants"].append("%d:%d %s" % (key[0], key[1], " ".join(toks[:nb])))
            if ours == t2:
                status = "after_basmala_strip"
            elif drop_page_signs(ours) == drop_page_signs(t2):
                status = "after_sign_removal"
        if status:
            res[status] += 1
        else:
            res["different"].append({"at": "%d:%d" % key, "ours": ours, "tanzil": theirs})
        per[key] = (status or "DIFFERENT", theirs)
    return res, per


def cmd_verify(paths, seed=20261202):
    report = {"generated_at": utcnow()}
    hard_fail = []
    d = collect(paths)
    words, ayahs, chapters, layout, notes = d["words"], d["ayahs"], d["chapters"], d["layout"], d["notes"]

    # 1. counts and contiguity
    sp = structural_problems(d)
    pages_seen = sorted(set(w["page"] for w in words if w["page"] is not None))
    layout_max = max(la for p, l, t, c, f, la, s in layout if t == "ayah")
    api_words = len(words) - len(notes["splits"])
    report["counts"] = {
        "surahs": len(chapters), "ayahs": len(ayahs), "pages": len(pages_seen), "words": len(words),
        "api_words": api_words, "words_split_in_two": notes["splits"],
        "layout_max_word_id": layout_max,
        "word_ids_contiguous_from_1": [w["id"] for w in words] == list(range(1, len(words) + 1)),
        "end_markers": sum(1 for w in words if w["kind"] == "end"),
        "structural_problems": sp,
    }
    if sp or len(chapters) != SURAHS or len(ayahs) != AYAHS or pages_seen != list(range(1, PAGES + 1)) \
            or len(words) != layout_max or layout_max != WORDS:
        hard_fail.append("counts")

    # 2. API ids vs layout ids
    report["api_word_ids"] = {
        "equal_to_layout_id": sum(1 for w in words if w["api_id"] == w["id"]), "of": len(words),
        "note": "API word ids are database keys, not layout ids. The layout id is the rank of the word "
                "when all words are ordered by (surah, ayah, position), after three API words are split "
                "in two.",
    }

    # 3. lines on every page: API's own page/line (v1_page, line_v1) against the layout
    mism, n_ayah_lines = line_mismatches(words, layout, "api_page", "api_line")
    word_line_disagree = [
        {"id": w["id"], "at": "%d:%d:%d" % (w["surah"], w["ayah"], w["position"]), "text": w["text"],
         "layout": [w["page"], w["line"]], "api": [w["api_page"], w["api_line"]]}
        for w in words if (w["page"], w["line"]) != (w["api_page"], w["api_line"])]
    own, _ = line_mismatches(words, layout)
    report["lines"] = {
        "layout_ayah_lines": n_ayah_lines, "layout_lines_total": len(layout),
        "lines_not_reproduced_by_api_line_numbers": len(mism), "mismatches": mism,
        "words_whose_api_page_or_line_differs_from_layout": word_line_disagree,
        "lines_not_reproduced_by_final_words": len(own),
        "ayahs_where_api_verse_page_differs_from_first_word_page": [
            ("%d:%d" % (a["surah"], a["ayah"]), a["api_page"], a["page"]) for a in ayahs if a["api_page"] != a["page"]],
    }
    if own:
        hard_fail.append("lines")

    # 3b. which API fields describe which print
    proof = {"mushaf_param_sent": API_MUSHAF_V1,
             "note": "The mushaf= parameter changed nothing observable; the explicit fields are what count."}
    proof["v1_page+line_v1 vs V1 layout: mismatching lines"] = len(mism)
    if os.path.exists(paths.layout_v2):
        layout2, _info2 = load_layout(paths.layout_v2)
        proof["v1_page+line_v1 vs V2 layout: mismatching lines"] = len(line_mismatches(words, layout2, "api_page", "api_line")[0])
        proof["v2_page+line_v2 vs V2 layout: mismatching lines"] = len(line_mismatches(words, layout2, "api_page_v2", "api_line_v2")[0])
        proof["v2_page+line_v2 vs V1 layout: mismatching lines"] = len(line_mismatches(words, layout, "api_page_v2", "api_line_v2")[0])
        proof["pages where the V1 and V2 layouts differ"] = len(v1_v2_differing_pages(paths))
    report["which_print"] = proof

    # 4. glyph codes and fonts
    fonts = check_fonts(paths, words, layout)
    api_view = [dict(w, glyph_api=w["api_glyph"] if not w.get("split_half") else
                     ("".join(c for c in w["api_glyph"] if c != " ")[w["split_half"] - 1:w["split_half"]]))
                for w in words]
    fonts_api = check_fonts(paths, api_view, layout, glyph_key="glyph_api")
    report["glyphs"] = {
        "code_sequence": notes["glyph_sequence"],
        "pages_whose_api_codes_are_not_the_sequence": notes["glyph_sequence_mismatch_pages"],
        "pages_renumbered": notes["glyph_renumbered_pages"],
        "glyphs_moved_to_next_word": notes["glyphs_moved_to_next_word"],
        "words_whose_glyph_differs_from_api": sum(
            1 for w in words if not w.get("split_half") and w["glyph"] != w["api_glyph"]),
    }
    report["fonts"] = dict(fonts)
    report["fonts"]["glyphs_missing_count"] = len(fonts["glyphs_missing"])
    report["fonts"]["glyphs_empty_outline_count"] = len(fonts["glyphs_empty_outline"])
    report["fonts"]["lines_outside_tolerance_count"] = len(fonts["lines_outside_tolerance"])
    report["fonts"]["with_api_codes_unrepaired"] = {
        "lines_outside_tolerance_count": len(fonts_api["lines_outside_tolerance"]),
        "lines_outside_tolerance": fonts_api["lines_outside_tolerance"],
        "note": "same measurement with the API's own glyph codes but the layout's lines",
    }
    if fonts["fonts_missing"] or fonts["glyphs_missing"] or fonts["glyphs_empty_outline"] \
            or fonts["lines_outside_tolerance"]:
        hard_fail.append("fonts")

    # 5. text
    joined_bad = []
    for a in ayahs:
        ws = [w["text"] for w in words[a["first_word_id"] - 1:a["last_word_id"]] if w["kind"] == "word"]
        vt = a["text"].split()
        wt = " ".join(ws).split()
        if len(vt) != len(wt) or not all(_insertion_only(v, t) for v, t in zip(vt, wt)):
            joined_bad.append("%d:%d" % (a["surah"], a["ayah"]))
    kinds = {}
    for nt in notes["word_text"]:
        kinds[nt["kind"]] = kinds.get(nt["kind"], 0) + 1
    report["word_text"] = {
        "rule": "ayah text == its words joined by a space, once U+06ED and U+06E2 (tanween variant "
                "marks the API adds at word level) are deleted from the words",
        "ayahs_checked": len(ayahs), "ayahs_failing": joined_bad,
        "ayah_texts_with_surrounding_space_trimmed": notes["verse_text_trimmed"],
        "words_with_variant_marks": sum(1 for w in words if any(c in w["text"] for c in TANWEEN_VARIANT_MARKS)),
        "api_word_texts_not_used": kinds, "details": notes["word_text"],
    }
    if joined_bad:
        hard_fail.append("ayah text vs words")

    if os.path.exists(os.path.join(paths.tanzil, "quran-uthmani.txt")):
        tz, per = compare_with_tanzil(paths, ayahs)
        rng = random.Random(seed)
        picks = [(1, n) for n in range(1, 8)] + [(2, 255)] + [(112, n) for n in range(1, 5)]
        rand = rng.sample([(a["surah"], a["ayah"]) for a in ayahs], 5)
        text_of = {(a["surah"], a["ayah"]): a["text"] for a in ayahs}
        spot = []
        for key in picks + rand:
            status, theirs = per[key]
            spot.append({"at": "%d:%d" % key, "random": key in rand, "result": status,
                         "ours": text_of[key], "tanzil": theirs})
        tz["spot_checks"] = spot
        tz["random_seed"] = seed
        tz["different_count"] = len(tz["different"])
        report["tanzil_comparison"] = tz
        if tz["different"]:
            hard_fail.append("tanzil comparison")
    else:
        report["tanzil_comparison"] = "Tanzil text not fetched"
        hard_fail.append("tanzil comparison not run")

    report["sajdah"] = dict(notes["sajdah"], only_in_text=sorted(
        set(notes["sajdah"]["ayahs_with_sign"]) - set(notes["sajdah"]["api_sajdah_number_ayahs"])))

    # 6. anchors
    page_of = {(a["surah"], a["ayah"]): a["page"] for a in ayahs}
    p604 = sorted(set(w["surah"] for w in words if w["page"] == 604))
    anchors = {
        "2:255 page": page_of[(2, 255)], "18:1 page": page_of[(18, 1)], "page 604 surahs": p604,
        "ok": page_of[(2, 255)] == 42 and page_of[(18, 1)] == 293 and p604 == [112, 113, 114],
    }
    anchors["surahs_where_api_chapter_first_page_differs_from_ayah1_page"] = [
        (int(c["id"]), c["pages"][0], page_of[(int(c["id"]), 1)]) for c in chapters
        if c["pages"][0] != page_of[(int(c["id"]), 1)]]
    title_page = {s: p for p, l, t, c, f, la, s in layout if t == "surah_name"}
    anchors["surahs_whose_title_band_is_on_the_page_before_ayah_1"] = sorted(
        s for s, p in title_page.items() if p != page_of[(s, 1)])
    report["anchors"] = anchors
    if not anchors["ok"]:
        hard_fail.append("anchors")

    # 7. translation
    raw_trans, _ = parse_tanzil(os.path.join(paths.tanzil_trans, PRIMARY_TRANSLATION + ".txt"))
    trans, _hdr, corrections = load_translation(paths)
    tr = {"id": PRIMARY_TRANSLATION, "ayahs": len(trans),
          "covers_all_ayahs": sorted(trans) == sorted(page_of),
          "empty": ["%d:%d" % k for k, v in trans.items() if not v.strip()],
          "non_ascii_ayahs": sum(1 for v in trans.values() if not v.isascii()),
          "corrections_applied": corrections}
    qmap = load_quran_com_translation(paths, QURAN_COM_PICKTHALL_ID)
    if qmap is not None:
        before = [k for k in sorted(raw_trans) if _one_space(qmap.get(k, "")) != _one_space(raw_trans[k])]
        diff = [k for k in sorted(trans) if _one_space(qmap.get(k, "")) != _one_space(trans[k])]
        tr["quran_com_copy_ayahs"] = len(qmap)
        tr["tanzil_file_differs_from_quran_com_copy"] = len(before)
        tr["differs_from_quran_com_copy"] = len(diff)
        tr["differences"] = [{"at": "%d:%d" % k, "ours": trans[k], "quran_com": qmap.get(k)} for k in diff[:20]]
    report["translation"] = tr
    if not tr["covers_all_ayahs"] or tr["empty"]:
        hard_fail.append("translation")

    # 8. the built database, if present, must agree with what was just checked
    if os.path.exists(paths.db):
        con = ro(paths.db)
        try:
            dbc = {t: con.execute("SELECT count(*) FROM %s" % t).fetchone()[0]
                   for t in ("surahs", "ayahs", "words", "lines", "pages", "translation_texts", "sources")}
            dbc["integrity_check"] = con.execute("PRAGMA integrity_check").fetchone()[0]
            dbc["max_word_id"] = con.execute("SELECT max(id) FROM words").fetchone()[0]
            dbc["line_ranges_disagreeing_with_words"] = con.execute(
                "SELECT count(*) FROM lines l WHERE l.type='ayah' AND ("
                " (SELECT min(id) FROM words w WHERE w.page=l.page AND w.line=l.line) != l.first_word_id OR"
                " (SELECT max(id) FROM words w WHERE w.page=l.page AND w.line=l.line) != l.last_word_id OR"
                " (SELECT count(*) FROM words w WHERE w.page=l.page AND w.line=l.line) != l.last_word_id - l.first_word_id + 1)"
            ).fetchone()[0]
            rows = con.execute("SELECT id, surah, ayah, position, kind, text, glyph, page, line FROM words ORDER BY id").fetchall()
            want = [(w["id"], w["surah"], w["ayah"], w["position"], w["kind"], w["text"], w["glyph"], w["page"], w["line"])
                    for w in words]
            dbc["words_identical_to_verified_set"] = rows == want
            arows = con.execute("SELECT surah, ayah, text, page FROM ayahs ORDER BY id").fetchall()
            dbc["ayahs_identical_to_verified_set"] = arows == [(a["surah"], a["ayah"], a["text"], a["page"]) for a in ayahs]
            dbc["size_bytes"] = os.path.getsize(paths.db)
            dbc["built_at"] = con.execute("SELECT value FROM meta WHERE key='built_at'").fetchone()[0]
        finally:
            con.close()
        report["database"] = dbc
        if dbc["integrity_check"] != "ok" or dbc["line_ranges_disagreeing_with_words"] or dbc["words"] != WORDS \
                or not dbc["words_identical_to_verified_set"] or not dbc["ayahs_identical_to_verified_set"]:
            hard_fail.append("database")
    else:
        report["database"] = "not built yet"

    report["failed_checks"] = hard_fail
    with open(paths.report, "w", encoding="utf-8") as f:
        json.dump(report, f, ensure_ascii=False, indent=1)
    print_summary(report, paths)
    return 1 if hard_fail else 0


def print_summary(r, paths):
    def j(x):
        return json.dumps(x, ensure_ascii=False)

    c = r["counts"]
    print("VERIFY  (full report: %s)" % paths.report)
    print(" surahs %d  ayahs %d  pages %d  words %d  layout max word id %d  ids contiguous from 1: %s  end markers %d"
          % (c["surahs"], c["ayahs"], c["pages"], c["words"], c["layout_max_word_id"],
             c["word_ids_contiguous_from_1"], c["end_markers"]))
    print(" API words %d; split in two to match the layout: %d" % (c["api_words"], len(c["words_split_in_two"])))
    for s in c["words_split_in_two"]:
        print("   SPLIT %s" % j(s))
    print(" structural problems: %d" % len(c["structural_problems"]))
    for s in c["structural_problems"][:20]:
        print("   PROBLEM %s" % s)
    a = r["api_word_ids"]
    print(" API word id == layout id for %d of %d words (so ids are mapped by rank, not copied)"
          % (a["equal_to_layout_id"], a["of"]))
    l = r["lines"]
    print(" layout: %d ayah lines of %d lines" % (l["layout_ayah_lines"], l["layout_lines_total"]))
    print(" lines NOT reproduced by grouping API words on v1_page/line_v1: %d" % l["lines_not_reproduced_by_api_line_numbers"])
    for m in l["mismatches"][:30]:
        print("   MISMATCH %s" % j(m))
    print(" words whose API page/line differs from the layout: %d" % len(l["words_whose_api_page_or_line_differs_from_layout"]))
    for m in l["words_whose_api_page_or_line_differs_from_layout"][:30]:
        print("   WORD %s" % j(m))
    print(" lines not reproduced by the final words (page/line taken from the layout): %d" % l["lines_not_reproduced_by_final_words"])
    print(" ayahs whose API verse page differs from the page of their first word: %d"
          % len(l["ayahs_where_api_verse_page_differs_from_first_word_page"]))
    print(" which print: %s" % j(r["which_print"]))
    g = r["glyphs"]
    print(" glyph codes: sequence %s; pages off the sequence %s; pages renumbered %s; words whose glyph differs from API: %d"
          % (j(g["code_sequence"]), g["pages_whose_api_codes_are_not_the_sequence"], j(g["pages_renumbered"]),
             g["words_whose_glyph_differs_from_api"]))
    for m in g["glyphs_moved_to_next_word"]:
        print("   MOVED %s" % j(m))
    f = r["fonts"]
    print(" fonts present %d/604; glyphs checked %d (+%d spaces); missing %d; empty outline %d"
          % (f["fonts_present"], f["glyphs_checked"], f["space_characters_in_glyph_strings"],
             f["glyphs_missing_count"], f["glyphs_empty_outline_count"]))
    for m in (f["glyphs_missing"] + f["glyphs_empty_outline"])[:20]:
        print("   GLYPH %s" % j(m))
    print(" line widths: %d justified lines measured; outside +/-%.1f%% of the page median: %d; worst %.2f%%; "
          "page spread median %.2f%% max %.2f%%"
          % (f["justified_lines_measured"], f["width_tolerance_percent"], f["lines_outside_tolerance_count"],
             f["worst_line_deviation_percent"], f["median_page_spread_percent"], f["max_page_spread_percent"]))
    for m in f["lines_outside_tolerance"][:20]:
        print("   WIDTH %s" % j(m))
    u = f["with_api_codes_unrepaired"]
    print(" same test with the API's unrepaired glyph codes: %d lines outside tolerance %s"
          % (u["lines_outside_tolerance_count"],
             sorted(set(x["page"] for x in u["lines_outside_tolerance"]))))
    wt = r["word_text"]
    print(" ayah text vs its words (%s): %d of %d hold" % ("variant marks deleted", wt["ayahs_checked"] - len(wt["ayahs_failing"]), wt["ayahs_checked"]))
    print("   ayah texts trimmed of surrounding space: %d; words carrying variant marks: %d; API word texts not used: %s"
          % (wt["ayah_texts_with_surrounding_space_trimmed"], wt["words_with_variant_marks"], j(wt["api_word_texts_not_used"])))
    for nt in wt["details"][:30]:
        print("   TEXT %s" % j(nt))
    t = r["tanzil_comparison"]
    if isinstance(t, dict):
        print(" Tanzil Uthmani 1.1: exact %d, after basmala strip %d, after rub/sajdah sign removal %d, DIFFERENT %d"
              % (t["exact"], t["after_basmala_strip"], t["after_sign_removal"], t["different_count"]))
        for s in t["spot_checks"]:
            print("   spot %-7s %s%s" % (s["at"], s["result"], "  (random, seed %d)" % t["random_seed"] if s["random"] else ""))
        print("   signs: %s; basmala prefix variants: %s" % (j(t["sign_counts"]), j(t["basmala_prefix_variants"])))
        for dd in t["different"][:10]:
            print("   DIFF %s" % j(dd))
    else:
        print(" Tanzil comparison: %s" % t)
    sj = r["sajdah"]
    print(" sajdah: %d ayahs carry the sign; the API numbers %d of them; only in the text: %s"
          % (len(sj["ayahs_with_sign"]), len(sj["api_sajdah_number_ayahs"]), sj["only_in_text"]))
    print(" anchors: %s" % j(r["anchors"]))
    tr = r["translation"]
    print(" translation %s: %d ayahs, covers all %s; Tanzil file differs from the quran.com copy in %s ayahs; "
          "%d corrections applied; %s still differ"
          % (tr["id"], tr["ayahs"], tr["covers_all_ayahs"], tr.get("tanzil_file_differs_from_quran_com_copy", "n/a"),
             len(tr["corrections_applied"]), tr.get("differs_from_quran_com_copy", "n/a")))
    for dd in tr["corrections_applied"]:
        print("   CORRECTED %s" % j(dd))
    for dd in tr.get("differences", [])[:10]:
        print("   TRANS-DIFF %s" % j(dd))
    print(" database: %s" % j(r["database"]))
    print(" RESULT: %s" % ("FAILED: " + ", ".join(r["failed_checks"]) if r["failed_checks"] else "all checks passed"))


# --------------------------------------------------------------------------


def main(argv=None):
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("command", choices=["fetch", "fonts", "build", "verify", "all"])
    ap.add_argument("--root", default=os.path.dirname(here), help="repository root (default: parent of scripts/)")
    args = ap.parse_args(argv)
    paths = Paths(args.root)
    if not os.path.exists(paths.layout_v1):
        raise SystemExit("layout database missing: %s" % paths.layout_v1)
    t0 = time.time()
    status = 0
    if args.command in ("fetch", "all"):
        cmd_fetch(paths)
    if args.command in ("fonts", "all"):
        cmd_fonts(paths)
    if args.command in ("build", "all"):
        cmd_build(paths)
    if args.command in ("verify", "all"):
        status = cmd_verify(paths)
    log("%s finished in %.1fs" % (args.command, time.time() - t0))
    return status


if __name__ == "__main__":
    sys.exit(main())
