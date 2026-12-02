//! Shared by the integration tests and the `page` example: loads the JSON
//! page fixtures written by `tests/fixtures/make_fixtures.py` and finds fonts.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use quran_tty_core::{AyahRef, Line, LineKind, Page, Word, WordKind};
use quran_tty_render::FontConfig;

pub fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

/// quran-tty's data directory: `$QURAN_TTY_DATA_DIR`, else `data/` at the workspace root.
pub fn data_dir() -> PathBuf {
    match std::env::var_os("QURAN_TTY_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("data"),
    }
}

pub fn font_config() -> FontConfig {
    FontConfig::from_data_dir(data_dir())
}

/// Reads one fixture file into a `quran_tty_core::Page`.
pub fn load_page(path: &Path) -> Page {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let number = doc["page"].as_u64().expect("page") as u16;
    let lines = doc["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| {
            let kind = match line["kind"].as_str().expect("kind") {
                "ayahs" => LineKind::Ayahs,
                "basmala" => LineKind::Basmala,
                "surah_name" => LineKind::SurahName { surah: line["surah"].as_u64().expect("surah") as u16 },
                other => panic!("unknown line kind {other}"),
            };
            let words = line["words"]
                .as_array()
                .expect("words")
                .iter()
                .map(|w| Word {
                    id: w["id"].as_u64().expect("id") as u32,
                    at: AyahRef::new(w["surah"].as_u64().expect("surah") as u16, w["ayah"].as_u64().expect("ayah") as u16),
                    page: number,
                    position: w["position"].as_u64().expect("position") as u16,
                    kind: if w["kind"] == "end" { WordKind::AyahEnd } else { WordKind::Word },
                    text: w["text"].as_str().expect("text").to_owned(),
                    glyph: w["glyph"].as_str().map(str::to_owned),
                })
                .collect();
            Line {
                number: line["number"].as_u64().expect("number") as u8,
                kind,
                centered: line["centered"].as_bool().expect("centered"),
                words,
            }
        })
        .collect();
    Page { number, lines }
}

/// The fixture for a page number, e.g. `page(3)` reads `page003.json`.
pub fn page(number: u16) -> Page {
    load_page(&fixture_dir().join(format!("page{number:03}.json")))
}

/// Writes a straight-alpha RGBA bitmap as a PNG.
pub fn write_png(path: &Path, bitmap: &quran_tty_core::Bitmap) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("create output directory");
    }
    let file = std::fs::File::create(path).unwrap_or_else(|e| panic!("creating {}: {e}", path.display()));
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), bitmap.width, bitmap.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(&bitmap.data).expect("png data");
}
