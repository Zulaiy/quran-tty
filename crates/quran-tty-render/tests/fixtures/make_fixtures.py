#!/usr/bin/env python3
"""Build JSON page fixtures for the quran-tty-render tests and examples.

Throwaway tooling: quran-tty-render must not depend on quran-tty-data, so this script joins
the QUL layout database (which line holds which word ids) with the quran.com
API (the words, their text and their QPC V1 glyph codes) for a handful of
pages and writes one JSON file per page next to this script.

Run from anywhere, standard library only:

    python3 -I crates/quran-tty-render/tests/fixtures/make_fixtures.py \
        --root /home/claude/tq-app 1 2 3 187 528 597 604

API responses are cached under <root>/data/raw/render-fixtures-cache/ and are
treated as untrusted data: parsed as JSON, never executed.
"""
import argparse
import json
import os
import sqlite3
import sys
import urllib.request

API = (
    "https://api.quran.com/api/v4/verses/by_page/{page}?words=true"
    "&word_fields=code_v1,text_uthmani,line_number,page_number,v1_page"
    "&per_page=50&page={api_page}&mushaf=2"
)
LINE_KIND = {"ayah": "ayahs", "surah_name": "surah_name", "basmallah": "basmala"}


def fetch_page(page, cache_dir):
    """All verses of a mushaf page, following the API's pagination."""
    verses = []
    api_page = 1
    while True:
        path = os.path.join(cache_dir, f"by_page_{page}_m2_{api_page}.json")
        if not os.path.exists(path):
            url = API.format(page=page, api_page=api_page)
            req = urllib.request.Request(url, headers={"User-Agent": "fixture-builder", "Accept": "application/json"})
            with urllib.request.urlopen(req, timeout=60) as resp:
                body = resp.read()
            json.loads(body)  # refuse to cache something that is not JSON
            with open(path, "wb") as fh:
                fh.write(body)
        with open(path, "rb") as fh:
            doc = json.load(fh)
        verses.extend(doc["verses"])
        nxt = doc.get("pagination", {}).get("next_page")
        if not nxt:
            return verses
        api_page = nxt


def build(page, db, cache_dir):
    layout = db.execute(
        "select line_number, line_type, is_centered, first_word_id, last_word_id, surah_number"
        " from pages where page_number = ? order by line_number",
        (page,),
    ).fetchall()
    if not layout:
        raise SystemExit(f"page {page}: not in the layout database")

    by_line = {}
    for verse in fetch_page(page, cache_dir):
        surah, ayah = (int(x) for x in verse["verse_key"].split(":"))
        for w in sorted(verse["words"], key=lambda w: w["position"]):
            if w.get("v1_page") != page:
                raise SystemExit(f"page {page}: word {verse['verse_key']}:{w['position']} has v1_page {w.get('v1_page')}")
            by_line.setdefault(w["line_number"], []).append((surah, ayah, w))

    lines = []
    for number, line_type, centered, first, last, surah_number in layout:
        line = {"number": number, "kind": LINE_KIND[line_type], "centered": bool(centered), "words": []}
        if line_type == "surah_name":
            line["surah"] = int(surah_number)
        if line_type == "ayah":
            words = by_line.pop(number, [])
            want = int(last) - int(first) + 1
            if len(words) != want:
                raise SystemExit(
                    f"page {page} line {number}: layout has {want} words ({first}..{last}), API has {len(words)};"
                    " the API mushaf does not match this layout"
                )
            for offset, (surah, ayah, w) in enumerate(words):
                line["words"].append(
                    {
                        "id": int(first) + offset,
                        "surah": surah,
                        "ayah": ayah,
                        "position": w["position"],
                        "kind": "end" if w["char_type_name"] == "end" else "word",
                        "text": w["text_uthmani"],
                        "glyph": w["code_v1"],
                    }
                )
        lines.append(line)
    if by_line:
        raise SystemExit(f"page {page}: API has words on lines {sorted(by_line)} that the layout calls non-ayah lines")
    return {"page": page, "mushaf": "qpc-v1", "lines": lines}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", required=True, help="repository root (holds data/ and crates/)")
    ap.add_argument("pages", nargs="+", type=int)
    args = ap.parse_args()

    db_path = os.path.join(args.root, "data", "raw", "qpc-v1-layout", "qpc-v1-15-lines.db")
    cache_dir = os.path.join(args.root, "data", "raw", "render-fixtures-cache")
    out_dir = os.path.join(args.root, "crates", "quran-tty-render", "tests", "fixtures")
    os.makedirs(cache_dir, exist_ok=True)
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    for page in args.pages:
        fixture = build(page, db, cache_dir)
        out = os.path.join(out_dir, f"page{page:03d}.json")
        with open(out, "w", encoding="utf-8") as fh:
            json.dump(fixture, fh, ensure_ascii=False, indent=1)
            fh.write("\n")
        n = sum(len(l["words"]) for l in fixture["lines"])
        print(f"page {page}: {len(fixture['lines'])} lines, {n} words -> {out}", file=sys.stderr)


if __name__ == "__main__":
    main()
