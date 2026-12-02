//! Recitation data: who recites, where each ayah's sound file is, and when
//! each word is spoken. Pure functions over the quran.com API's answers;
//! `audio.rs` does the fetching and playing.

use quran_tty_core::{AyahRef, Result};

pub const RECITERS_URL: &str = "https://api.quran.com/api/v4/resources/recitations";

/// Mishari Rashid al-`Afasy, the default.
pub const DEFAULT_RECITER: (u32, &str) = (7, "Mishari Rashid al-`Afasy");

/// Every ayah of a surah for one recitation: file and word timings.
pub fn timings_url(recitation: u32, surah: u16) -> String {
    format!("https://api.quran.com/api/v4/recitations/{recitation}/by_chapter/{surah}?per_page=300&fields=segments,duration")
}

/// Full address of a sound file from the path the API gives.
pub fn audio_url(path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_string()
    } else if let Some(rest) = path.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        format!("https://verses.quran.com/{}", path.trim_start_matches('/'))
    }
}

/// A stretch of sound and the words spoken in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    /// First word of the stretch, as a 1-based position in the ayah.
    pub word: u16,
    /// Last word of the stretch (the same as `word` for most).
    pub last: u16,
    pub start_ms: u32,
    pub end_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AyahAudio {
    pub at: AyahRef,
    /// As the API gives it; see [`audio_url`].
    pub path: String,
    pub segments: Vec<Segment>,
    /// Whole seconds, as reported; the real length comes from playing.
    pub duration_s: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reciter {
    pub id: u32,
    pub name: String,
    /// "Murattal", "Mujawwad", "Muallim", when the API says.
    pub style: Option<String>,
}

impl Reciter {
    pub fn label(&self) -> String {
        match &self.style {
            Some(style) => format!("{} · {style}", self.name),
            None => self.name.clone(),
        }
    }
}

/// The API writes numbers as numbers for some reciters and as strings for
/// others.
fn number(v: &serde_json::Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok())
}

pub fn parse_timings(json: &[u8]) -> Result<Vec<AyahAudio>> {
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    let files = doc
        .get("audio_files")
        .and_then(|f| f.as_array())
        .ok_or_else(|| anyhow::anyhow!("the answer lists no audio files"))?;
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        let key = f.get("verse_key").and_then(|k| k.as_str()).ok_or_else(|| anyhow::anyhow!("an audio file has no ayah"))?;
        let at: AyahRef = key.parse()?;
        let path = f.get("url").and_then(|u| u.as_str()).unwrap_or("").to_string();
        anyhow::ensure!(!path.is_empty(), "no sound file for {at}");
        // Segments are [first word index, end word index, start ms, end ms],
        // word indexes counted from zero with the end exclusive. Anything
        // malformed is skipped: timings are a nicety, sound is not.
        let mut segments: Vec<Segment> = f
            .get("segments")
            .and_then(|s| s.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|s| {
                        let s = s.as_array()?;
                        let (a, b, start, end) = (number(s.first()?)?, number(s.get(1)?)?, number(s.get(2)?)?, number(s.get(3)?)?);
                        (end > start && b > a).then(|| Segment {
                            word: a as u16 + 1,
                            last: b as u16,
                            start_ms: start as u32,
                            end_ms: end as u32,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        segments.sort_by_key(|s| s.start_ms);
        out.push(AyahAudio { at, path, segments, duration_s: f.get("duration").and_then(number).map(|d| d as u32) });
    }
    Ok(out)
}

pub fn parse_reciters(json: &[u8]) -> Result<Vec<Reciter>> {
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    let list = doc
        .get("recitations")
        .and_then(|r| r.as_array())
        .ok_or_else(|| anyhow::anyhow!("the answer lists no reciters"))?;
    let mut out: Vec<Reciter> = list
        .iter()
        .filter_map(|r| {
            let id = u32::try_from(number(r.get("id")?)?).ok()?;
            let name = r.get("reciter_name")?.as_str()?.trim().to_string();
            let style = r.get("style").and_then(|s| s.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            (!name.is_empty()).then_some(Reciter { id, name, style })
        })
        .collect();
    out.sort_by(|a, b| (&a.name, &a.style).cmp(&(&b.name, &b.style)));
    Ok(out)
}

/// The API counts one word where the mushaf, and so quran-tty, has two in these
/// three ayahs (surah, ayah, position of the first of the two). Words after
/// it are one further along in quran-tty's numbering.
const SPLIT_WORDS: [(u16, u16, u16); 3] = [(2, 181, 3), (8, 6, 4), (13, 37, 8)];

/// quran-tty's word position for a word position in the API's numbering.
pub fn local_position(at: AyahRef, api_position: u16) -> u16 {
    match SPLIT_WORDS.iter().find(|(s, a, _)| (*s, *a) == (at.surah, at.ayah)) {
        Some((_, _, split)) if api_position > *split => api_position + 1,
        _ => api_position,
    }
}

/// The word being spoken at `pos_ms`: the latest segment that has started.
/// Before the first word starts there is none; between words the one just
/// spoken stays, so the highlight does not flicker in the gaps.
pub fn word_at(segments: &[Segment], pos_ms: u32) -> Option<u16> {
    segments.iter().take_while(|s| s.start_ms <= pos_ms).last().map(|s| s.word)
}

/// "0:07" from milliseconds.
pub fn clock(ms: u32) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timings_parse_numbers_and_strings() {
        let json = br#"{"audio_files":[
            {"verse_key":"1:1","segments":[[0,1,60,610],[1,2,620,1310],[2,3,1320,2450],[3,4,2460,5970]],"duration":6,"url":"Alafasy/mp3/001001.mp3"},
            {"verse_key":"1:2","segments":[["0","1","380","730"],["1","4","740","3082"],[1],[2,3,9,9]],"duration":"3","url":"Sudais/mp3/001002.mp3"},
            {"verse_key":"1:3","url":"//mirror.example/x.mp3"}
        ]}"#;
        let t = parse_timings(json).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].at, AyahRef::new(1, 1));
        assert_eq!(t[0].segments.len(), 4);
        assert_eq!(t[0].segments[3], Segment { word: 4, last: 4, start_ms: 2460, end_ms: 5970 });
        assert_eq!(t[0].duration_s, Some(6));
        // Strings, a stretch covering words 2 to 4, and two malformed entries dropped.
        assert_eq!(t[1].segments, vec![
            Segment { word: 1, last: 1, start_ms: 380, end_ms: 730 },
            Segment { word: 2, last: 4, start_ms: 740, end_ms: 3082 },
        ]);
        assert_eq!(t[1].duration_s, Some(3));
        assert!(t[2].segments.is_empty());
        assert!(parse_timings(br#"{"audio_files":[{"verse_key":"1:1"}]}"#).is_err(), "an ayah without a file is an error");
        assert!(parse_timings(b"{}").is_err());
    }

    #[test]
    fn sound_addresses() {
        assert_eq!(audio_url("Alafasy/mp3/001001.mp3"), "https://verses.quran.com/Alafasy/mp3/001001.mp3");
        assert_eq!(audio_url("//mirror.example/x.mp3"), "https://mirror.example/x.mp3");
        assert_eq!(audio_url("https://a.example/x.mp3"), "https://a.example/x.mp3");
    }

    #[test]
    fn the_word_follows_the_voice() {
        let s = parse_timings(br#"{"audio_files":[{"verse_key":"1:5","segments":[[0,1,30,970],[1,2,980,1710],[2,3,1720,2870],[3,4,2880,6290]],"url":"x"}]}"#).unwrap();
        let seg = &s[0].segments;
        assert_eq!(word_at(seg, 0), None, "nothing before the first word starts");
        assert_eq!(word_at(seg, 30), Some(1));
        assert_eq!(word_at(seg, 975), Some(1), "the gap between words keeps the last one");
        assert_eq!(word_at(seg, 980), Some(2));
        assert_eq!(word_at(seg, 5000), Some(4));
        assert_eq!(word_at(seg, 99_999), Some(4));
        assert_eq!(word_at(&[], 500), None);
    }

    #[test]
    fn split_words_shift_later_positions() {
        assert_eq!(local_position(AyahRef::new(2, 181), 3), 3);
        assert_eq!(local_position(AyahRef::new(2, 181), 4), 5);
        assert_eq!(local_position(AyahRef::new(2, 180), 4), 4);
        assert_eq!(local_position(AyahRef::new(13, 37), 9), 10);
    }

    #[test]
    fn reciters_parse_and_sort() {
        let json = br#"{"recitations":[
            {"id":7,"reciter_name":"Mishari Rashid al-`Afasy","style":null},
            {"id":2,"reciter_name":"AbdulBaset AbdulSamad","style":"Murattal"},
            {"id":1,"reciter_name":"AbdulBaset AbdulSamad","style":"Mujawwad"},
            {"id":"x","reciter_name":"skipped"}
        ]}"#;
        let r = parse_reciters(json).unwrap();
        assert_eq!(r.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 2, 7]);
        assert_eq!(r[0].label(), "AbdulBaset AbdulSamad · Mujawwad");
        assert_eq!(r[2].label(), "Mishari Rashid al-`Afasy");
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(6_290), "0:06");
        assert_eq!(clock(125_000), "2:05");
    }
}
