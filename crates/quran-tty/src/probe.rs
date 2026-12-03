//! Asking the terminal what it can do, instead of guessing from the
//! environment.
//!
//! One round trip at startup: the kitty graphics support query, plus requests
//! for the cell size in pixels. Every terminal answers the device-attributes
//! request that ends the batch, so the wait is over as soon as that arrives;
//! that answer also says whether the terminal draws sixel images (feature 4);
//! a terminal that stays silent costs one timeout and leaves the guesswork in
//! place.
//!
//! Only on Unix for now. Reading raw replies from a Windows console needs a
//! different mechanism, so there the environment and `QURAN_TTY_CELL_PX` decide.

use std::time::Duration;

use quran_tty_kitty::{interpret_query, Reply};

/// Image id used by the support query (the feature query uses the next one).
const QUERY_ID: u32 = 31;

/// What the terminal said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    /// The terminal answered at all (its device attributes arrived in time).
    pub answered: bool,
    /// Kitty graphics: `Some(true)` it said yes, `Some(false)` it answered
    /// but not the graphics query, `None` no usable answer.
    pub kitty: Option<bool>,
    /// The terminal supports Unicode placeholders for images.
    pub placeholders: bool,
    /// Its device attributes list sixel graphics.
    pub sixel: bool,
    /// Size of one cell in device pixels, when the terminal reported it.
    pub cell_px: Option<(u16, u16)>,
}

/// Turn collected replies into a verdict. `size` is the screen in cells,
/// used when only the text-area pixel size was reported.
pub fn interpret(replies: &[Reply], size: Option<(u16, u16)>, tmux: bool) -> Probe {
    let mut probe = Probe::default();
    if let Some(support) = interpret_query(replies, QUERY_ID) {
        probe.answered = true;
        probe.placeholders = support.unicode_placeholders;
        // tmux swallows the graphics query unless passthrough is allowed, so
        // silence there proves nothing about the terminal behind it.
        probe.kitty = if support.graphics || !tmux { Some(support.graphics) } else { None };
    }
    probe.sixel = replies.iter().any(|r| matches!(r, Reply::DeviceAttributes(attrs) if attrs.iter().skip(1).any(|&a| a == 4)));
    let sane = |w: u32, h: u32| (2..=200).contains(&w) && (2..=400).contains(&h);
    for reply in replies {
        match *reply {
            Reply::CellPixels { width, height } if sane(width, height) => {
                probe.cell_px = Some((width as u16, height as u16));
            }
            Reply::TextAreaPixels { width, height } if probe.cell_px.is_none() => {
                if let Some((cols, rows)) = size {
                    if let Some((w, h)) = quran_tty_kitty::cell_size(width, height, cols.into(), rows.into()) {
                        if sane(w, h) {
                            probe.cell_px = Some((w as u16, h as u16));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    probe
}

/// The bytes that ask the questions.
pub fn questions(tmux: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(quran_tty_kitty::REQUEST_CELL_PIXELS.as_bytes());
    out.extend_from_slice(quran_tty_kitty::REQUEST_TEXT_AREA_PIXELS.as_bytes());
    let kitty = quran_tty_kitty::Kitty { tmux_passthrough: tmux, ..quran_tty_kitty::Kitty::default() };
    // Writing to a Vec cannot fail.
    let _ = kitty.query(&mut out, QUERY_ID);
    out
}

/// Ask the terminal and wait up to `timeout` for its answers. Returns an
/// empty [`Probe`] when stdin or stdout is not a terminal, or on platforms
/// where the replies cannot be read.
pub fn run(tmux: bool, timeout: Duration) -> Probe {
    imp::run(tmux, timeout)
}

#[cfg(unix)]
mod imp {
    use std::io::{self, IsTerminal, Write};
    use std::time::{Duration, Instant};

    use ratatui::crossterm::terminal;
    use quran_tty_kitty::{interpret_query, ReplyParser};

    use super::{interpret, questions, Probe, QUERY_ID};

    pub fn run(tmux: bool, timeout: Duration) -> Probe {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Probe::default();
        }
        // Raw mode, so the answers arrive unbuffered and are not echoed.
        let was_raw = terminal::is_raw_mode_enabled().unwrap_or(false);
        if !was_raw && terminal::enable_raw_mode().is_err() {
            return Probe::default();
        }
        let replies = ask(tmux, timeout);
        if !was_raw {
            let _ = terminal::disable_raw_mode();
        }
        interpret(&replies, terminal::size().ok(), tmux)
    }

    fn ask(tmux: bool, timeout: Duration) -> Vec<quran_tty_kitty::Reply> {
        let mut out = io::stdout();
        if out.write_all(&questions(tmux)).and_then(|_| out.flush()).is_err() {
            return Vec::new();
        }
        let deadline = Instant::now() + timeout;
        let mut parser = ReplyParser::new();
        let mut replies = Vec::new();
        let mut buf = [0u8; 4096];
        while interpret_query(&replies, QUERY_ID).is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let mut fd = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
            // SAFETY: `fd` is one valid pollfd that outlives the call.
            let ready = unsafe { libc::poll(&mut fd, 1, left.as_millis().min(i32::MAX as u128) as i32) };
            if ready <= 0 {
                if ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            // SAFETY: reads at most `buf.len()` bytes into `buf`.
            let n = unsafe { libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
            // Key presses typed during the probe are dropped.
            let (mut got, _keys) = parser.feed(&buf[..n as usize]);
            replies.append(&mut got);
        }
        replies
    }
}

#[cfg(not(unix))]
mod imp {
    use std::time::Duration;

    pub fn run(_tmux: bool, _timeout: Duration) -> super::Probe {
        super::Probe::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_tty_kitty::ReplyParser;

    fn replies(bytes: &[u8]) -> Vec<Reply> {
        ReplyParser::new().feed(bytes).0
    }

    #[test]
    fn a_kitty_terminal_is_recognised_with_its_cell_size() {
        let r = replies(b"\x1b[6;22;10t\x1b[4;990;1600t\x1b_Gi=31;OK\x1b\\\x1b_Gi=32,e=T,U=1;OK\x1b\\\x1b[?62;c");
        assert_eq!(
            interpret(&r, Some((160, 45)), false),
            Probe { answered: true, kitty: Some(true), placeholders: true, sixel: false, cell_px: Some((10, 22)) }
        );
    }

    #[test]
    fn a_plain_terminal_says_no_and_text_area_gives_the_cell() {
        let r = replies(b"\x1b[4;900;1600t\x1b[?1;2c");
        assert_eq!(
            interpret(&r, Some((160, 45)), false),
            Probe { answered: true, kitty: Some(false), placeholders: false, sixel: false, cell_px: Some((10, 20)) }
        );
    }

    #[test]
    fn windows_terminal_offers_sixel() {
        // What Windows Terminal 1.22 answers: no kitty graphics, sixel (4)
        // among its device attributes, cells of 10 × 20.
        let r = replies(b"\x1b[6;20;10t\x1b[4;820;1460t\x1b[?61;4;6;7;14;21;22;23;24;28;32;42c");
        let p = interpret(&r, Some((146, 41)), false);
        assert_eq!((p.answered, p.kitty, p.sixel, p.cell_px), (true, Some(false), true, Some((10, 20))));
        // The conformance level comes first and is not a feature: 4 there
        // means nothing.
        assert!(!interpret(&replies(b"\x1b[?4;6c"), None, false).sixel);
    }

    #[test]
    fn silence_is_not_an_answer() {
        assert_eq!(interpret(&[], Some((80, 24)), false), Probe::default());
        // Graphics answered but the batch never finished: still undecided.
        assert_eq!(interpret(&replies(b"\x1b_Gi=31;OK\x1b\\"), None, false).kitty, None);
    }

    #[test]
    fn tmux_silence_about_graphics_stays_undecided() {
        let r = replies(b"\x1b[?1;2c");
        assert_eq!(interpret(&r, None, true).kitty, None);
        let r = replies(b"\x1b_Gi=31;OK\x1b\\\x1b[?1;2c");
        assert_eq!(interpret(&r, None, true).kitty, Some(true));
    }

    #[test]
    fn absurd_sizes_are_ignored() {
        let r = replies(b"\x1b[6;0;0t\x1b[4;0;0t\x1b[?1c");
        assert_eq!(interpret(&r, Some((80, 24)), false).cell_px, None);
    }

    #[test]
    fn questions_end_with_device_attributes() {
        let q = questions(false);
        assert!(q.starts_with(b"\x1b[16t\x1b[14t\x1b_Gi=31,"));
        assert!(q.ends_with(b"\x1b[c"));
        assert!(questions(true).windows(7).any(|w| w == b"\x1bPtmux;"));
    }
}
