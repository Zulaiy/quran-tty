//! Search over the translation and over the Arabic text.
//!
//! Both scopes work the same way. The query is folded and looked for as one
//! phrase (a substring of the folded ayah text, so the beginning of a word
//! matches too). Only if no ayah holds the phrase is the query split at
//! spaces, and then an ayah is a hit when every term occurs in it somewhere.
//! Hits come back in mushaf order. The highlight span covers the phrase, or
//! in the fallback the first term.
//!
//! Arabic is matched against two folded forms of every ayah: the Uthmani
//! spelling of the mushaf and the modern (imlaei) spelling. A reader who
//! types الكتاب or العالمين finds the ayahs although the mushaf writes
//! ٱلْكِتَـٰب and ٱلْعَـٰلَمِين with a dagger alef, and one who types الرحمن finds
//! it in either spelling.

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter};
use quran_tty_core::{AyahRef, Result, SearchHit};

use crate::fold::{fold_arabic, fold_arabic_mapped, fold_latin, fold_latin_mapped};
use crate::Store;

/// More terms than this are ignored; nobody types that many and it keeps the
/// SQL statement bounded.
const MAX_TERMS: usize = 12;

fn terms(folded: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for t in folded.split(' ') {
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
            if out.len() == MAX_TERMS {
                break;
            }
        }
    }
    out
}

fn sql_limit(limit: usize) -> Value {
    Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX))
}

/// The needles to try, in order: the whole phrase, then (when the query has
/// several words) all of its terms.
fn attempts<'a>(folded: &'a str, terms: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut out = vec![vec![folded]];
    if terms.len() > 1 {
        out.push(terms.to_vec());
    }
    out
}

pub(crate) fn translation(store: &Store, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let folded = fold_latin(query);
    let terms = terms(&folded);
    let Some(translation) = store.translation_id() else {
        return Ok(Vec::new());
    };
    if terms.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }

    for needles in attempts(&folded, &terms) {
        let mut sql = String::from(
            "SELECT surah, ayah, text FROM translation_texts WHERE translation_id = ?1",
        );
        let mut args: Vec<Value> = vec![Value::Text(translation.to_owned())];
        for t in &needles {
            args.push(Value::Text((*t).to_owned()));
            sql.push_str(&format!(" AND instr(text_folded, ?{}) > 0", args.len()));
        }
        args.push(sql_limit(limit));
        sql.push_str(&format!(" ORDER BY surah, ayah LIMIT ?{}", args.len()));

        let mut st = store.translation_conn().prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| {
            Ok((AyahRef::new(r.get(0)?, r.get(1)?), r.get::<_, String>(2)?))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (at, text) = row?;
            let mapped = fold_latin_mapped(&text);
            let span = mapped
                .text
                .find(needles[0])
                .and_then(|i| mapped.source_span(&text, i, i + needles[0].len()));
            hits.push(SearchHit { at, span });
        }
        if !hits.is_empty() {
            return Ok(hits);
        }
    }
    Ok(Vec::new())
}

pub(crate) fn arabic(store: &Store, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let folded = fold_arabic(query);
    let terms = terms(&folded);
    if terms.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }

    for needles in attempts(&folded, &terms) {
        let mut sql = String::from("SELECT surah, ayah, text, fold_imlaei FROM ayahs WHERE 1");
        let mut args: Vec<Value> = Vec::new();
        for t in &needles {
            args.push(Value::Text((*t).to_owned()));
            let n = args.len();
            sql.push_str(&format!(
                " AND (instr(fold_uthmani, ?{n}) > 0 OR instr(fold_imlaei, ?{n}) > 0)"
            ));
        }
        args.push(sql_limit(limit));
        sql.push_str(&format!(" ORDER BY id LIMIT ?{}", args.len()));

        let mut st = store.conn().prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| {
            Ok((
                AyahRef::new(r.get(0)?, r.get(1)?),
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (at, text, imlaei) = row?;
            let needle = needles[0];
            // Letter-exact when the Uthmani spelling holds the match,
            // otherwise the words whose modern spelling holds it.
            let uthmani = fold_arabic_mapped(&text);
            let span = match uthmani.text.find(needle) {
                Some(i) => uthmani.source_span(&text, i, i + needle.len()),
                None => match imlaei.find(needle) {
                    Some(i) => imlaei_span(store, at, &text, i, i + needle.len())?,
                    None => None,
                },
            };
            hits.push(SearchHit { at, span });
        }
        if !hits.is_empty() {
            return Ok(hits);
        }
    }
    Ok(Vec::new())
}

/// A match found only in the modern spelling cannot be mapped letter by
/// letter onto the Uthmani text, so it is widened to whole words: the words
/// of the ayah whose imlaei forms the match touches.
///
/// `start..end` is a byte range of the ayah's `fold_imlaei` string. Returns a
/// byte range of `text` (the ayah's Uthmani text), or `None` if the words do
/// not line up with the text.
fn imlaei_span(
    store: &Store,
    at: AyahRef,
    text: &str,
    start: usize,
    end: usize,
) -> Result<Option<(usize, usize)>> {
    let mut st = store.conn().prepare_cached(
        "SELECT text, coalesce(text_imlaei, '') FROM words \
         WHERE surah = ?1 AND ayah = ?2 AND kind = 'word' ORDER BY position",
    )?;
    let words = st
        .query_map(params![at.surah, at.ayah], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // Byte range of every space-separated token of the ayah text.
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut offset = 0;
    for tok in text.split(' ') {
        if !tok.is_empty() {
            tokens.push((offset, offset + tok.len()));
        }
        offset += tok.len() + 1;
    }

    // Walk the words: where each sits in the joined imlaei fold, and which
    // tokens of the ayah text it owns (a word with a pause mark owns two).
    let mut joined_len = 0usize;
    let mut token_at = 0usize;
    let mut first: Option<usize> = None;
    let mut last: Option<usize> = None;
    for (word_text, word_imlaei) in &words {
        let owned = word_text.split(' ').filter(|t| !t.is_empty()).count();
        let word_tokens = (token_at, token_at + owned);
        token_at += owned;
        let f = fold_arabic(word_imlaei);
        if f.is_empty() {
            continue;
        }
        let lo = if joined_len == 0 { 0 } else { joined_len + 1 };
        let hi = lo + f.len();
        joined_len = hi;
        if hi > start && lo < end && owned > 0 {
            first.get_or_insert(word_tokens.0);
            last = Some(word_tokens.1 - 1);
        }
    }
    if token_at != tokens.len() {
        return Ok(None);
    }
    Ok(match (first, last) {
        (Some(a), Some(b)) => Some((tokens[a].0, tokens[b].1)),
        _ => None,
    })
}
