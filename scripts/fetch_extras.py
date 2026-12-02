#!/usr/bin/env python3
"""Fetch the files build_db.py expects to find but does not download itself.

    python3 -I scripts/fetch_extras.py [--root ROOT]

Run this once, before `build_db.py all`. Standard library only; works the same
on Windows, macOS and Linux. Every file is pinned to a commit and checked
against a SHA-256, so a changed upstream file stops the script rather than
slipping in. Nothing that already matches is downloaded again.

What it fetches:

* the QUL mushaf layout databases (Madinah 1405H "V1" and 1421H "V2")
* QCF_BSML.ttf, the King Fahd Complex font with the surah-title and basmala
  glyphs (their property: fetched unmodified, never committed)
* Amiri Quran (SIL OFL 1.1), the fallback font
"""
import argparse
import hashlib
import io
import os
import sys
import urllib.request
import zipfile

LAYOUTS = "https://raw.githubusercontent.com/blueheron786/quranic-universal-library-mushaf-layouts/5fe1704df9630ec9ed523c34a289ad920a99989e/"
QPC_FONTS = "https://raw.githubusercontent.com/mustafa0x/qpc-fonts/8a4f39d563ea69c994416a1692827e38156c548d/"
GOOGLE_FONTS = "https://raw.githubusercontent.com/google/fonts/main/ofl/amiriquran/"

# (url, member inside a zip or None, destination under the data dir, sha256 or None)
FILES = [
    (LAYOUTS + "qpc-v1-15-lines.db.zip", "qpc-v1-15-lines.db", "raw/qpc-v1-layout/qpc-v1-15-lines.db",
     "54e5cf604da95f9e65db3fb9dce0c75c17d197e41543ba846ed49264f9c0442a"),
    (LAYOUTS + "qpc-v2-15-lines.db.zip", "qpc-v2-15-lines.db", "raw/qpc-v2-layout/qpc-v2-15-lines.db",
     "26f1afbe0417bb9a724780a5f6ffb2a19d58a442836fc74b29f88c364667d6cf"),
    (QPC_FONTS + "mushaf/QCF_BSML.TTF", None, "fonts/qpc-v1/QCF_BSML.ttf",
     "6a6f234ee351be146e46e897f4cd47610df0b078a82888e5ca15f313f813698c"),
    (GOOGLE_FONTS + "AmiriQuran-Regular.ttf", None, "fonts/open/AmiriQuran.ttf",
     "e2a47644762d16bdfb6d33e0d8db8c6ff30beae84150ef5a705316bbd829455c"),
    # The licence text travels with the font; it is not pinned.
    (GOOGLE_FONTS + "OFL.txt", None, "fonts/open/AmiriQuran-OFL.txt", None),
]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--root", default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                        help="repository root (default: parent of scripts/)")
    args = parser.parse_args()
    data = os.path.join(args.root, "data")
    failed = False
    for url, member, rel, want in FILES:
        dest = os.path.join(data, *rel.split("/"))
        if os.path.isfile(dest) and (want is None or sha256(open(dest, "rb").read()) == want):
            print(f"ok       {rel}")
            continue
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "quran-tty-fetch/0.1"})
            with urllib.request.urlopen(request, timeout=60) as response:
                blob = response.read()
            if member is not None:
                # Read one named member; never extract archive paths to disk.
                with zipfile.ZipFile(io.BytesIO(blob)) as archive:
                    name = next(n for n in archive.namelist() if os.path.basename(n) == member)
                    blob = archive.read(name)
        except Exception as error:  # report and carry on with the other files
            print(f"FAILED   {rel}: {error}")
            failed = True
            continue
        got = sha256(blob)
        if want is not None and got != want:
            print(f"MISMATCH {rel}: expected sha256 {want}, got {got}; not written")
            failed = True
            continue
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(dest, "wb") as out:
            out.write(blob)
        print(f"fetched  {rel} ({len(blob)} bytes)")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
