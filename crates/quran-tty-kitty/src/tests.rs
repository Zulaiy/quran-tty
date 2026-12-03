//! Tests decode what the encoder wrote with a decoder that shares no code
//! with it, then compare against the input and against the rules in the spec.

use super::*;

/// One graphics escape code, split into its control keys and raw payload.
#[derive(Debug)]
struct Apc {
    keys: Vec<(String, String)>,
    payload: Vec<u8>,
}

impl Apc {
    fn get(&self, k: &str) -> Option<&str> {
        self.keys.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
}

/// Split a byte stream into graphics escape codes. Panics on anything else,
/// so stray bytes between codes fail the test.
fn split(mut bytes: &[u8]) -> Vec<Apc> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        assert!(bytes.starts_with(b"\x1b_G"), "expected ESC _ G, got {:?}", &bytes[..bytes.len().min(12)]);
        let end = bytes.windows(2).position(|w| w == b"\x1b\\").expect("unterminated APC");
        let body = &bytes[3..end];
        let (control, payload) = match body.iter().position(|&b| b == b';') {
            Some(i) => (&body[..i], &body[i + 1..]),
            None => (body, &body[body.len()..]),
        };
        let control = std::str::from_utf8(control).unwrap();
        assert!(!control.starts_with(',') && !control.ends_with(','), "stray comma in {control:?}");
        let keys = control
            .split(',')
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or_else(|| panic!("bad pair {p:?}"));
                assert_eq!(k.len(), 1, "keys are single characters: {k:?}");
                (k.to_string(), v.to_string())
            })
            .collect();
        out.push(Apc { keys, payload: payload.to_vec() });
        bytes = &bytes[end + 2..];
    }
    out
}

fn unbase64(data: &[u8]) -> Vec<u8> {
    fn val(c: u8) -> u32 {
        match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("not base64: {c}"),
        }
    }
    assert_eq!(data.len() % 4, 0, "base64 length must be a multiple of 4");
    let mut out = Vec::new();
    for q in data.chunks(4) {
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        let n = q.iter().fold(0u32, |n, &c| n << 6 | if c == b'=' { 0 } else { val(c) });
        out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8][..3 - pad]);
    }
    out
}

/// Check the chunking rules and return the first chunk plus the whole payload.
fn reassemble(apcs: &[Apc]) -> (&Apc, Vec<u8>) {
    let mut joined = Vec::new();
    for (n, apc) in apcs.iter().enumerate() {
        let last = n + 1 == apcs.len();
        assert!(apc.payload.len() <= CHUNK, "chunk {n} is {} bytes", apc.payload.len());
        if !last {
            assert_eq!(apc.payload.len() % 4, 0, "chunk {n} is not a multiple of 4");
            assert_eq!(apc.get("m"), Some("1"), "chunk {n} must say more follows");
        } else {
            assert!(matches!(apc.get("m"), None | Some("0")), "last chunk must not say more follows");
        }
        if n > 0 {
            for (k, _) in &apc.keys {
                assert!(k == "m" || k == "q", "continuation chunk {n} has key {k}");
            }
            assert!(apc.get("m").is_some(), "continuation chunk {n} needs m");
        }
        joined.extend_from_slice(&apc.payload);
    }
    (&apcs[0], unbase64(&joined))
}

fn pixels(len: usize) -> Vec<u8> {
    // Not compressible to nothing, not all one value.
    (0..len).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect()
}

#[test]
fn rgba_round_trips_uncompressed_across_many_chunks() {
    let (w, h) = (61, 47); // 11468 bytes: not a multiple of 3, several chunks
    let px = pixels(w * h * 4);
    let image = ImageData::rgba(w as u32, h as u32, &px).unwrap();
    let kitty = Kitty { compress: false, ..Kitty::default() };
    let mut out = Vec::new();
    kitty.transmit(&mut out, 9, &image).unwrap();
    let apcs = split(&out);
    assert!(apcs.len() > 3, "expected several chunks, got {}", apcs.len());
    let (first, data) = reassemble(&apcs);
    assert_eq!(data, px);
    assert_eq!(first.get("a"), Some("t"));
    assert_eq!(first.get("i"), Some("9"));
    assert_eq!(first.get("f"), Some("32"));
    assert_eq!(first.get("s"), Some("61"));
    assert_eq!(first.get("v"), Some("47"));
    assert_eq!(first.get("o"), None);
    assert_eq!(first.get("q"), Some("2"));
}

#[test]
fn rgb_round_trips_compressed() {
    let (w, h) = (40, 30);
    let px = pixels(w * h * 3);
    let image = ImageData::rgb(w as u32, h as u32, &px).unwrap();
    let mut out = Vec::new();
    Kitty::default().transmit(&mut out, 1, &image).unwrap();
    let apcs = split(&out);
    let (first, data) = reassemble(&apcs);
    assert_eq!(first.get("f"), Some("24"));
    assert_eq!(first.get("o"), Some("z"));
    let inflated = miniz_oxide::inflate::decompress_to_vec_zlib(&data).unwrap();
    assert_eq!(inflated, px);
}

#[test]
fn single_chunk_has_no_m_key_and_exact_sizes_work() {
    // 3072 raw bytes encode to exactly 4096: one full chunk and nothing after.
    let px = pixels(3072);
    let image = ImageData::rgb(32, 32, &px).unwrap();
    let kitty = Kitty { compress: false, ..Kitty::default() };
    let mut out = Vec::new();
    kitty.transmit(&mut out, 2, &image).unwrap();
    let apcs = split(&out);
    assert_eq!(apcs.len(), 1);
    assert_eq!(apcs[0].payload.len(), 4096);
    assert_eq!(apcs[0].get("m"), None);
    assert_eq!(reassemble(&apcs).1, px);
}

#[test]
fn png_is_sent_as_is() {
    let fake_png = pixels(5000);
    let mut out = Vec::new();
    Kitty::default().transmit(&mut out, 3, &ImageData::png(&fake_png)).unwrap();
    let apcs = split(&out);
    let (first, data) = reassemble(&apcs);
    assert_eq!(first.get("f"), Some("100"));
    assert_eq!(first.get("o"), None, "PNG must not be recompressed");
    assert_eq!(first.get("s"), None);
    assert_eq!(data, fake_png);
}

#[test]
fn transmit_and_place_carries_layout_keys_on_first_chunk_only() {
    let px = pixels(100 * 100 * 4);
    let image = ImageData::rgba(100, 100, &px).unwrap();
    let placement = Placement::cells(40, 20).keep_cursor().z_index(-1).id(5).offset(3, 4);
    let kitty = Kitty { compress: false, ..Kitty::default() };
    let mut out = Vec::new();
    kitty.transmit_and_place(&mut out, 77, &image, &placement).unwrap();
    let apcs = split(&out);
    let (first, data) = reassemble(&apcs);
    assert_eq!(data, px);
    for (k, v) in [("a", "T"), ("i", "77"), ("p", "5"), ("c", "40"), ("r", "20"), ("X", "3"), ("Y", "4"), ("z", "-1"), ("C", "1")] {
        assert_eq!(first.get(k), Some(v), "key {k}");
    }
}

#[test]
fn place_and_delete_match_the_spec_examples() {
    let verbose = Kitty { quiet: Quiet::Verbose, ..Kitty::default() };
    let s = |f: &dyn Fn(&mut Vec<u8>)| {
        let mut out = Vec::new();
        f(&mut out);
        String::from_utf8(out).unwrap()
    };
    assert_eq!(s(&|o| verbose.place(o, 10, &Placement::natural()).unwrap()), "\x1b_Ga=p,i=10\x1b\\");
    assert_eq!(
        s(&|o| verbose.place(o, 10, &Placement::cells(8, 4).unicode_placeholder()).unwrap()),
        "\x1b_Ga=p,i=10,c=8,r=4,U=1\x1b\\"
    );
    // The examples under "Deleting images".
    assert_eq!(s(&|o| verbose.delete(o, Delete::Image { id: 10, placement: None, free: false }).unwrap()), "\x1b_Ga=d,d=i,i=10\x1b\\");
    assert_eq!(s(&|o| verbose.delete(o, Delete::Image { id: 10, placement: Some(7), free: false }).unwrap()), "\x1b_Ga=d,d=i,i=10,p=7\x1b\\");
    assert_eq!(s(&|o| verbose.delete(o, Delete::ZIndex { z: -1, free: true }).unwrap()), "\x1b_Ga=d,d=Z,z=-1\x1b\\");
    assert_eq!(s(&|o| verbose.delete(o, Delete::AtCell { col: 3, row: 4, free: false }).unwrap()), "\x1b_Ga=d,d=p,x=3,y=4\x1b\\");
    assert_eq!(s(&|o| verbose.delete(o, Delete::AllVisible { free: true }).unwrap()), "\x1b_Ga=d,d=A\x1b\\");
    // Quiet is appended when asked for.
    assert_eq!(s(&|o| Kitty::default().delete(o, Delete::AtCursor { free: false }).unwrap()), "\x1b_Ga=d,d=c,q=2\x1b\\");
}

#[test]
fn query_matches_the_spec_example() {
    let mut out = Vec::new();
    Kitty::default().query(&mut out, 31).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b_Ga=q,i=32,e=T,U=1\x1b\\\x1b[c"
    );
}

#[test]
fn zero_id_and_wrong_sizes_are_rejected() {
    let px = pixels(16);
    assert!(ImageData::rgba(2, 2, &px[..15]).is_err());
    assert!(ImageData::rgb(2, 2, &px).is_err());
    assert!(ImageData::rgba(0, 4, &[]).is_err());
    let image = ImageData::rgba(2, 2, &px).unwrap();
    assert!(Kitty::default().transmit(&mut Vec::new(), 0, &image).is_err());
}

#[test]
fn tmux_passthrough_wraps_each_code_and_doubles_escapes() {
    let px = pixels(4 * 4 * 4);
    let image = ImageData::rgba(4, 4, &px).unwrap();
    let kitty = Kitty { tmux_passthrough: true, compress: false, ..Kitty::default() };
    let mut out = Vec::new();
    kitty.transmit(&mut out, 4, &image).unwrap();
    assert!(out.starts_with(b"\x1bPtmux;\x1b\x1b_G"));
    assert!(out.ends_with(b"\x1b\x1b\\\x1b\\"));
    // Undo the wrapping and check the inner code is intact.
    let inner = &out[b"\x1bPtmux;".len()..out.len() - 2];
    let mut undone = Vec::new();
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == 0x1b {
            assert_eq!(inner[i + 1], 0x1b, "every ESC must be doubled");
            i += 1;
        }
        undone.push(inner[i]);
        i += 1;
    }
    assert_eq!(reassemble(&split(&undone)).1, px);
}

#[test]
fn placeholders_match_the_spec_examples() {
    // "here is how you can print a 2x2 placeholder for image ID 42"
    assert_eq!(placeholder_cell(42, 0, 0).unwrap(), "\u{10EEEE}\u{0305}\u{0305}");
    assert_eq!(placeholder_cell(42, 0, 1).unwrap(), "\u{10EEEE}\u{0305}\u{030D}");
    assert_eq!(placeholder_cell(42, 1, 0).unwrap(), "\u{10EEEE}\u{030D}\u{0305}");
    assert_eq!(placeholder_cell(42, 1, 1).unwrap(), "\u{10EEEE}\u{030D}\u{030D}");
    // "the placeholder for the image ID 33554474 = 42 + (2 << 24)"
    assert_eq!(placeholder_cell(33554474, 0, 1).unwrap(), "\u{10EEEE}\u{0305}\u{030D}\u{030E}");
    assert_eq!(placeholder_color(33554474), (0, 0, 42));
    assert_eq!(placeholder_color(0x00AB_CDEF), (0xAB, 0xCD, 0xEF));
    assert_eq!(
        placeholder_row(42, 1, 2).unwrap(),
        "\x1b[38;2;0;0;42m\u{10EEEE}\u{030D}\u{0305}\u{10EEEE}\u{030D}\u{030D}\x1b[39m"
    );
    assert_eq!(DIACRITICS.len(), 297);
    assert!(placeholder_cell(1, 297, 0).is_none());
    assert!(placeholder_cell(1, 296, 296).is_some());
}

#[test]
fn replies_parse_even_when_split_and_surrounded_by_keys() {
    let stream = b"j\x1b_Gi=31;OK\x1b\\k\x1b_Gi=32,e=T,U=1;OK\x1b\\\x1b[?62;c\x1b[A";
    // Feed one byte at a time: the worst possible fragmentation.
    let mut parser = ReplyParser::new();
    let (mut replies, mut other) = (Vec::new(), Vec::new());
    for b in stream {
        let (r, o) = parser.feed(&[*b]);
        replies.extend(r);
        other.extend(o);
    }
    assert_eq!(replies.len(), 3, "{replies:?}");
    assert!(matches!(&replies[0], Reply::Graphics { id: Some(31), result: Ok(()), .. }));
    assert_eq!(replies[2], Reply::DeviceAttributes(vec![62]));
    assert_eq!(other, b"jk\x1b[A", "key presses must come back untouched");
    assert!(parser.pending().is_empty());
    assert_eq!(interpret_query(&replies, 31), Some(Support { graphics: true, unicode_placeholders: true }));
}

#[test]
fn device_attributes_keep_their_numbers() {
    // Windows Terminal: VT420-level, with sixel (4) among its features.
    let (replies, _) = ReplyParser::new().feed(b"\x1b[?61;4;6;7;14;21;22;23;24;28;32;42c");
    assert_eq!(replies, vec![Reply::DeviceAttributes(vec![61, 4, 6, 7, 14, 21, 22, 23, 24, 28, 32, 42])]);
}

#[test]
fn query_interpretation_covers_every_outcome() {
    let parse = |s: &[u8]| ReplyParser::new().feed(s).0;
    // No device attributes yet: undecided.
    assert_eq!(interpret_query(&parse(b"\x1b_Gi=31;OK\x1b\\"), 31), None);
    // Device attributes only: not supported.
    assert_eq!(
        interpret_query(&parse(b"\x1b[?1;2c"), 31),
        Some(Support { graphics: false, unicode_placeholders: false })
    );
    // Supported, but the terminal ignores feature queries (reply without e).
    assert_eq!(
        interpret_query(&parse(b"\x1b_Gi=31;OK\x1b\\\x1b_Gi=32;OK\x1b\\\x1b[?62c"), 31),
        Some(Support { graphics: true, unicode_placeholders: false })
    );
    // An error answer to the query is not support.
    assert_eq!(
        interpret_query(&parse(b"\x1b_Gi=31;EINVAL:nope\x1b\\\x1b[?62c"), 31),
        Some(Support { graphics: false, unicode_placeholders: false })
    );
}

#[test]
fn error_and_placement_replies_parse() {
    let (replies, _) = ReplyParser::new().feed(b"\x1b_Gi=10,p=7;ENOENT:no such image\x1b\\");
    assert_eq!(
        replies,
        vec![Reply::Graphics {
            id: Some(10),
            placement: Some(7),
            keys: vec![("i".into(), "10".into()), ("p".into(), "7".into())],
            result: Err("ENOENT:no such image".into()),
        }]
    );
}

#[test]
fn pixel_size_replies_parse() {
    let (replies, other) = ReplyParser::new().feed(b"\x1b[4;900;1600t\x1b[6;22;10t\x1b[8;40;120t");
    assert_eq!(
        replies,
        vec![Reply::TextAreaPixels { width: 1600, height: 900 }, Reply::CellPixels { width: 10, height: 22 }]
    );
    assert_eq!(other, b"\x1b[8;40;120t", "unrelated CSI replies are passed through");
    assert_eq!(cell_size(1600, 900, 160, 45), Some((10, 20)));
    assert_eq!(cell_size(0, 0, 160, 45), None);
}

#[test]
fn env_hints() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
    };
    assert!(env_hint(env(&[("TERM", "xterm-kitty")])).likely_supported);
    assert!(env_hint(env(&[("TERM_PROGRAM", "WezTerm")])).likely_supported);
    assert!(env_hint(env(&[("TERM", "xterm-ghostty")])).likely_supported);
    let plain = env_hint(env(&[("TERM", "xterm-256color"), ("TMUX", "/tmp/tmux-0/default,1,0")]));
    assert!(!plain.likely_supported);
    assert!(plain.tmux);
}

#[test]
fn base64_matches_rfc_4648_vectors() {
    for (raw, enc) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
        assert_eq!(base64(raw.as_bytes()), enc);
        assert_eq!(unbase64(enc.as_bytes()), raw.as_bytes());
    }
}
