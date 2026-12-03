//! Parsing what the terminal sends back.

/// Something the terminal said in answer to a request from this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// An answer to a graphics command: `ESC _ G <keys> ; <message> ESC \`.
    Graphics {
        /// The `i` key: image id the answer is about.
        id: Option<u32>,
        /// The `p` key.
        placement: Option<u32>,
        /// Every key in the answer, in order (feature queries echo the
        /// supported keys here).
        keys: Vec<(String, String)>,
        /// `Ok(())` for `OK`, otherwise the error text such as `ENOENT:...`.
        result: Result<(), String>,
    },
    /// The answer to the primary device attributes request (`ESC [ ? ... c`),
    /// with its numbers. The first is the conformance level; the rest are
    /// features, among them `4` for sixel graphics.
    DeviceAttributes(Vec<u32>),
    /// Answer to `CSI 14 t`: size of the text area in pixels.
    TextAreaPixels { width: u32, height: u32 },
    /// Answer to `CSI 16 t`: size of one cell in pixels.
    CellPixels { width: u32, height: u32 },
}

/// What a support query established.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Support {
    /// The terminal answered the query action with `OK`.
    pub graphics: bool,
    /// The feature query reported Unicode placeholder support (`U=1`).
    pub unicode_placeholders: bool,
}

/// Decide what the replies to [`crate::Kitty::query`] mean.
///
/// Returns `None` until the device attributes answer has arrived, because
/// only that answer proves the terminal has finished responding.
pub fn interpret_query(replies: &[Reply], id: u32) -> Option<Support> {
    if !replies.iter().any(|r| matches!(r, Reply::DeviceAttributes(_))) {
        return None;
    }
    let feature_id = id.wrapping_add(1).max(1);
    let mut support = Support { graphics: false, unicode_placeholders: false };
    for reply in replies {
        if let Reply::Graphics { id: Some(got), keys, result, .. } = reply {
            if *got == id && result.is_ok() {
                support.graphics = true;
            }
            if *got == feature_id {
                let has = |k: &str, v: &str| keys.iter().any(|(a, b)| a == k && b == v);
                if keys.iter().any(|(k, _)| k == "e") && has("U", "1") {
                    support.unicode_placeholders = true;
                }
            }
        }
    }
    Some(support)
}

/// Incremental parser for terminal replies.
///
/// Feed it whatever arrives on the tty. Replies can be split across reads and
/// mixed with key presses; bytes that are not part of a recognised reply are
/// handed back so the caller can treat them as ordinary input.
#[derive(Default, Debug)]
pub struct ReplyParser {
    buf: Vec<u8>,
}

impl ReplyParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add bytes; returns the replies completed so far and the bytes that
    /// were not part of any reply. An incomplete reply stays buffered.
    pub fn feed(&mut self, bytes: &[u8]) -> (Vec<Reply>, Vec<u8>) {
        self.buf.extend_from_slice(bytes);
        let mut replies = Vec::new();
        let mut other = Vec::new();
        let mut i = 0;
        let b = &self.buf;
        while i < b.len() {
            if b[i] != 0x1b {
                other.push(b[i]);
                i += 1;
                continue;
            }
            match b.get(i + 1) {
                None => break, // lone ESC at the end: wait for more
                Some(b'_') => match find(&b[i + 2..], b"\x1b\\") {
                    Some(end) => {
                        let body = &b[i + 2..i + 2 + end];
                        match parse_apc(body) {
                            Some(r) => replies.push(r),
                            None => other.extend_from_slice(&b[i..i + 2 + end + 2]),
                        }
                        i += 2 + end + 2;
                    }
                    None => break,
                },
                Some(b'[') => {
                    // CSI: parameters 0x30..=0x3F, intermediates 0x20..=0x2F, final 0x40..=0x7E.
                    let rest = &b[i + 2..];
                    match rest.iter().position(|c| (0x40..=0x7e).contains(c)) {
                        Some(end) => {
                            let seq = &b[i..i + 2 + end + 1];
                            match parse_csi(&rest[..end], rest[end]) {
                                Some(r) => replies.push(r),
                                None => other.extend_from_slice(seq),
                            }
                            i += 2 + end + 1;
                        }
                        None => break,
                    }
                }
                Some(_) => {
                    other.push(b[i]);
                    i += 1;
                }
            }
        }
        self.buf.drain(..i);
        (replies, other)
    }

    /// Bytes of an unfinished sequence still held back.
    pub fn pending(&self) -> &[u8] {
        &self.buf
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_apc(body: &[u8]) -> Option<Reply> {
    let body = std::str::from_utf8(body).ok()?.strip_prefix('G')?;
    let (control, message) = body.split_once(';').unwrap_or((body, ""));
    let mut keys = Vec::new();
    for pair in control.split(',').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=')?;
        keys.push((k.to_string(), v.to_string()));
    }
    let num = |name: &str| keys.iter().find(|(k, _)| k == name).and_then(|(_, v)| v.parse().ok());
    Some(Reply::Graphics {
        id: num("i"),
        placement: num("p"),
        result: if message == "OK" { Ok(()) } else { Err(message.to_string()) },
        keys,
    })
}

fn parse_csi(params: &[u8], final_byte: u8) -> Option<Reply> {
    let params = std::str::from_utf8(params).ok()?;
    match final_byte {
        b'c' if params.starts_with('?') => {
            Some(Reply::DeviceAttributes(params[1..].split(';').filter_map(|p| p.parse().ok()).collect()))
        }
        b't' => {
            let mut it = params.split(';').map(|p| p.parse::<u32>().ok());
            let (kind, height, width) = (it.next()??, it.next()??, it.next()??);
            match kind {
                4 => Some(Reply::TextAreaPixels { width, height }),
                6 => Some(Reply::CellPixels { width, height }),
                _ => None,
            }
        }
        _ => None,
    }
}
