//! The catalogue of translations on offer and how to read what it returns.
//!
//! quran-tty ships one public-domain translation. Others are fetched, when the
//! reader asks for one, from the quran.com API to the reader's own machine
//! (into `user.db`). Their licences vary and are the reader's to check
//! before sharing them; quran-tty says so where it lists them.

use quran_tty_core::{Result, Translation};

pub const CATALOGUE_URL: &str = "https://api.quran.com/api/v4/resources/translations";

/// Where the full text of one catalogue entry lives.
pub fn texts_url(resource_id: u32) -> String {
    format!("https://api.quran.com/api/v4/quran/translations/{resource_id}")
}

/// One translation on offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogueItem {
    pub resource_id: u32,
    pub name: String,
    pub author: String,
    /// Lower-case language name, e.g. "english", "hausa".
    pub language: String,
}

impl CatalogueItem {
    /// Id under which this entry is installed.
    pub fn id(&self) -> String {
        format!("qc.{}", self.resource_id)
    }

    pub fn to_translation(&self) -> Translation {
        Translation {
            id: self.id(),
            name: self.name.clone(),
            translator: self.author.clone(),
            language: self.language.clone(),
            year: None,
            rtl: is_rtl(&self.language),
            licence: "fetched from quran.com; see the translation's own terms".into(),
            builtin: false,
        }
    }

    /// Case-insensitive match of every word of `filter` against the
    /// language, name and author.
    pub fn matches(&self, filter: &str) -> bool {
        let hay = format!("{} {} {}", self.language, self.name, self.author).to_lowercase();
        filter.to_lowercase().split_whitespace().all(|w| hay.contains(w))
    }
}

/// Languages written right to left.
pub fn is_rtl(language: &str) -> bool {
    matches!(
        language.to_lowercase().as_str(),
        "arabic" | "urdu" | "persian" | "farsi" | "pashto" | "sindhi" | "kurdish" | "uyghur" | "uighur"
            | "divehi" | "dhivehi" | "hebrew" | "dari"
    )
}

/// Parse the catalogue, sorted by language and then name.
pub fn parse_catalogue(json: &[u8]) -> Result<Vec<CatalogueItem>> {
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    let list = doc
        .get("translations")
        .and_then(|t| t.as_array())
        .ok_or_else(|| anyhow::anyhow!("the catalogue has no list of translations"))?;
    let text = |v: &serde_json::Value, key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let mut items: Vec<CatalogueItem> = list
        .iter()
        .filter_map(|t| {
            let resource_id = u32::try_from(t.get("id")?.as_u64()?).ok()?;
            let name = text(t, "name");
            (!name.is_empty()).then(|| CatalogueItem {
                resource_id,
                name,
                author: text(t, "author_name"),
                language: text(t, "language_name").to_lowercase(),
            })
        })
        .collect();
    items.sort_by(|a, b| (&a.language, &a.name, a.resource_id).cmp(&(&b.language, &b.name, b.resource_id)));
    Ok(items)
}

/// Parse one translation: its ayahs in mushaf order, as plain text.
pub fn parse_texts(json: &[u8]) -> Result<Vec<String>> {
    let doc: serde_json::Value = serde_json::from_slice(json)?;
    let list = doc
        .get("translations")
        .and_then(|t| t.as_array())
        .ok_or_else(|| anyhow::anyhow!("the answer holds no translation"))?;
    list.iter()
        .map(|t| {
            t.get("text")
                .and_then(|x| x.as_str())
                .map(clean)
                .ok_or_else(|| anyhow::anyhow!("an ayah has no text"))
        })
        .collect()
}

/// Plain text from the API's lightly marked-up text: footnote markers go
/// (number and all), other tags are dropped, entities decoded, whitespace
/// collapsed.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find('>') else {
            // A lone "<" is text.
            out.push_str(tail);
            rest = "";
            break;
        };
        let tag = &tail[1..end];
        rest = &tail[end + 1..];
        if tag.starts_with("sup") {
            // A footnote marker: skip its content too.
            rest = rest.find("</sup>").map_or("", |close| &rest[close + "</sup>".len()..]);
        } else if tag.starts_with("br") || tag.starts_with("/p") {
            out.push(' ');
        }
    }
    out.push_str(rest);
    for (entity, plain) in [
        ("&nbsp;", " "),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ] {
        if out.contains(entity) {
            out = out.replace(entity, plain);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footnotes_tags_and_entities_are_removed() {
        assert_eq!(
            clean("In the name of Allāh,<sup foot_note=195932>1</sup> the Entirely Merciful, the Especially Merciful.<sup foot_note=195931>2</sup>"),
            "In the name of Allāh, the Entirely Merciful, the Especially Merciful."
        );
        assert_eq!(clean("  a <i>b</i>  &amp; c<br/>d &quot;e&quot; "), "a b & c d \"e\"");
        assert_eq!(clean("2 < 3 and so on"), "2 < 3 and so on");
        assert_eq!(clean("cut <sup foot_note=1>1"), "cut");
        assert_eq!(clean(""), "");
    }

    #[test]
    fn catalogue_parses_and_sorts() {
        let json = br#"{"translations":[
            {"id":20,"name":"Saheeh International","author_name":"Saheeh International","slug":"x","language_name":"english"},
            {"id":32,"name":"Hausa Translation(Abubakar Gumi)","author_name":"Abubakar Mahmoud Gumi","language_name":"hausa"},
            {"id":19,"name":"M. Pickthall","author_name":"Mohammed Marmaduke William Pickthall","language_name":"English"},
            {"id":"bad","name":"skipped","language_name":"english"},
            {"id":7,"name":"","language_name":"english"}
        ]}"#;
        let items = parse_catalogue(json).unwrap();
        assert_eq!(items.iter().map(|i| i.resource_id).collect::<Vec<_>>(), vec![19, 20, 32]);
        assert_eq!(items[0].language, "english");
        assert_eq!(items[2].id(), "qc.32");
        assert!(items[2].matches("hausa gumi"));
        assert!(!items[2].matches("hausa pickthall"));
        assert!(items[0].matches(""));
        let t = items[2].to_translation();
        assert_eq!((t.id.as_str(), t.rtl, t.builtin), ("qc.32", false, false));
        assert!(parse_catalogue(b"{}").is_err());
        assert!(parse_catalogue(b"not json").is_err());
    }

    #[test]
    fn texts_parse_in_order_and_are_cleaned() {
        let json = br#"{"translations":[{"resource_id":20,"text":"One<sup foot_note=1>1</sup>"},{"resource_id":20,"text":"Two"}],"meta":{}}"#;
        assert_eq!(parse_texts(json).unwrap(), vec!["One".to_string(), "Two".to_string()]);
        assert!(parse_texts(br#"{"translations":[{"resource_id":20}]}"#).is_err());
    }

    #[test]
    fn right_to_left_languages_are_flagged() {
        assert!(is_rtl("Urdu") && is_rtl("arabic") && is_rtl("persian"));
        assert!(!is_rtl("english") && !is_rtl("hausa") && !is_rtl("yoruba"));
    }
}
