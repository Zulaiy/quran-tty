//! Renders a page fixture to a PNG, for looking at.
//!
//! ```text
//! cargo run -p quran-tty-render --example page -- <fixture.json> <out.png>
//!     [--width W] [--height H] [--night] [--highlight S:A] [--no-frame]
//!     [--transparent]          ink only, on a transparent background
//!     [--no-page-fonts]        pretend the page fonts are not downloaded
//!     [--no-header-font]       pretend QCF_BSML.ttf is not downloaded
//!     [--text S:A]             render that ayah with render_text instead
//!     [--font-px PX]           em size for --text (default 56)
//!     [--highlight-word ID]    word to highlight with --text
//!     [--bench N]              time N renders
//!     [--metrics]              print the page geometry
//! ```
//!
//! Fonts are read from `$QURAN_TTY_DATA_DIR` or `data/` at the workspace root.

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::time::Instant;

use quran_tty_core::{AyahRef, PageOptions, PageRenderer, Rgba, TextOptions, Theme, Word};
use quran_tty_render::Renderer;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut positional: Vec<String> = Vec::new();
    let (mut width, mut height) = (940u32, 1520u32);
    let mut theme = Theme::CREAM;
    let mut highlight: Option<AyahRef> = None;
    let mut frame = true;
    let mut transparent = false;
    let mut config = common::font_config();
    let mut text: Option<AyahRef> = None;
    let mut font_px = 56.0f32;
    let mut highlight_word: Option<u32> = None;
    let mut bench = 0usize;
    let mut metrics = false;

    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().unwrap_or_else(|| panic!("{name} needs a value"));
        match arg.as_str() {
            "--width" => width = value("--width").parse().expect("--width"),
            "--height" => height = value("--height").parse().expect("--height"),
            "--night" => theme = Theme::NIGHT,
            "--highlight" => highlight = Some(value("--highlight").parse().expect("--highlight S:A")),
            "--no-frame" => frame = false,
            "--transparent" => transparent = true,
            "--no-page-fonts" => config.page_font_dir = PathBuf::from("/nonexistent/quran-tty-page-fonts"),
            "--no-header-font" => config.header_font = None,
            "--text" => text = Some(value("--text").parse().expect("--text S:A")),
            "--font-px" => font_px = value("--font-px").parse().expect("--font-px"),
            "--highlight-word" => highlight_word = Some(value("--highlight-word").parse().expect("--highlight-word")),
            "--bench" => bench = value("--bench").parse().expect("--bench"),
            "--metrics" => metrics = true,
            other if other.starts_with("--") => panic!("unknown option {other}"),
            _ => positional.push(arg),
        }
    }
    let [fixture, out] = positional.as_slice() else {
        eprintln!("usage: page <fixture.json> <out.png> [options]; see the top of examples/page.rs");
        std::process::exit(2);
    };
    if transparent {
        theme.paper = Rgba::TRANSPARENT;
    }

    let page = common::load_page(fixture.as_ref());
    let mut renderer = Renderer::new(config);
    let status = renderer.font_status(page.number);
    eprintln!("page {}: {status:?}", page.number);

    let rendered = if let Some(at) = text {
        let words: Vec<Word> =
            page.lines.iter().flat_map(|l| l.words.iter()).filter(|w| w.at == at).cloned().collect();
        assert!(!words.is_empty(), "ayah {at} is not on page {}", page.number);
        let opts = TextOptions { width, font_px, theme, highlight_word };
        let t = Instant::now();
        let rendered = renderer.render_text(&words, &opts).expect("render_text");
        eprintln!("render_text: {:.2} ms (first call, loads fonts)", t.elapsed().as_secs_f64() * 1e3);
        for _ in 0..bench {
            renderer.render_text(&words, &opts).expect("render_text");
        }
        if bench > 0 {
            let t = Instant::now();
            for _ in 0..bench {
                renderer.render_text(&words, &opts).expect("render_text");
            }
            eprintln!("render_text: {:.2} ms warm (mean of {bench})", t.elapsed().as_secs_f64() * 1e3 / bench as f64);
        }
        rendered
    } else {
        let opts = PageOptions { width, height, theme, highlight, frame };
        let t = Instant::now();
        let rendered = renderer.render_page(&page, &opts).expect("render_page");
        eprintln!("render_page: {:.2} ms (first call, loads fonts)", t.elapsed().as_secs_f64() * 1e3);
        if bench > 0 {
            let t = Instant::now();
            for _ in 0..bench {
                renderer.render_page(&page, &opts).expect("render_page");
            }
            eprintln!("render_page: {:.2} ms warm (mean of {bench})", t.elapsed().as_secs_f64() * 1e3 / bench as f64);
        }
        if metrics {
            let used = page.lines.iter().map(|l| l.number).max().unwrap_or(15);
            println!("{:?}", quran_tty_render::page_metrics(width, height, frame, used));
        }
        rendered
    };

    common::write_png(out.as_ref(), &rendered.bitmap);
    eprintln!("{}x{}, {} words -> {out}", rendered.bitmap.width, rendered.bitmap.height, rendered.words.len());
}
