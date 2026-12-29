//! Decoding and encoding Whisper token ids from the model's `tokenizer.json` (byte-level BPE:
//! each vocabulary entry is a string of "printable" stand-in characters, one per byte, using the
//! GPT-2 byte↔unicode table; special tokens are listed separately as added tokens).
//!
//! Encoding supports Whisper's `<|startofprev|>` prompt conditioning (custom vocabulary, proper
//! nouns, and filler-word preservation) in pure safe Rust with strict input and iteration bounds.

use std::collections::HashMap;

use crate::transcribe::SpeechError;

/// Generous ceiling above every published Whisper vocabulary, before allocating a dense id table.
const MAX_VOCAB_ID: u64 = 1_000_000;
/// Maximum number of BPE merges accepted from a `tokenizer.json` (hostile input cap).
const MAX_MERGES: usize = 500_000;
/// Maximum prompt bytes accepted by [`Tokenizer::encode`].
pub const MAX_PROMPT_BYTES: usize = 2_048;

pub struct Tokenizer {
    /// Bytes of each regular token, by id.
    bytes: Vec<Vec<u8>>,
    /// Byte-level BPE string -> token id (for prompt encoding).
    vocab_by_str: HashMap<String, u32>,
    /// BPE merge pair -> priority rank (lower rank merges first).
    merges: HashMap<(String, String), usize>,
    /// GPT-2 byte -> printable stand-in character (for prompt encoding).
    byte_to_char: [char; 256],
    /// Special (added) tokens by content and by id.
    special: HashMap<String, u32>,
    special_by_id: HashMap<u32, String>,
    pub eot: u32,
    pub sot: u32,
    pub transcribe: u32,
    pub translate: Option<u32>,
    pub no_timestamps: u32,
    pub no_speech: Option<u32>,
    /// `<|startofprev|>`: precedes initial prompt / custom-vocabulary tokens.
    pub start_of_prev: Option<u32>,
    /// `<|0.00|>`; every later id is a timestamp in 0.02 s steps.
    pub timestamp_begin: u32,
    /// Language tokens (`"en"` → id), multilingual models only.
    pub languages: Vec<(String, u32)>,
}

/// GPT-2's byte → printable character table, and its inverse.
fn byte_unicode_tables() -> ([char; 256], HashMap<char, u8>) {
    let mut bs: Vec<u32> = (b'!' as u32..=b'~' as u32).chain(0xA1..=0xAC).chain(0xAE..=0xFF).collect();
    let mut cs = bs.clone();
    let mut n = 0;
    for b in 0..256u32 {
        if !bs.contains(&b) {
            bs.push(b);
            cs.push(256 + n);
            n += 1;
        }
    }
    let mut b2c = ['\0'; 256];
    let mut c2b = HashMap::with_capacity(256);
    for (&b, &c) in bs.iter().zip(&cs) {
        if let Some(ch) = char::from_u32(c) {
            if let Some(slot) = b2c.get_mut(b as usize) {
                *slot = ch;
            }
            c2b.insert(ch, b as u8);
        }
    }
    (b2c, c2b)
}

fn parse_merges(v: &serde_json::Value) -> HashMap<(String, String), usize> {
    let mut merges = HashMap::new();
    let Some(arr) = v["model"]["merges"].as_array() else {
        return merges;
    };
    for (rank, entry) in arr.iter().take(MAX_MERGES).enumerate() {
        if let Some(line) = entry.as_str() {
            if let Some((a, b)) = line.split_once(' ') {
                merges.insert((a.to_string(), b.to_string()), rank);
            }
        } else if let Some(pair) = entry.as_array()
            && let (Some(a), Some(b)) = (pair.first().and_then(serde_json::Value::as_str), pair.get(1).and_then(serde_json::Value::as_str))
        {
            merges.insert((a.to_string(), b.to_string()), rank);
        }
    }
    merges
}

/// Split UTF-8 text into coarse GPT-2-like pre-tokens (keeping leading spaces attached to words)
/// so BPE merges operate per word/punctuation piece rather than across the entire string.
fn split_pretokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let start = i;
        if bytes[i] == b' ' && i + 1 < bytes.len() && bytes[i + 1] != b' ' {
            i += 1;
        }
        let Some(first) = text[i..].chars().next() else { break };
        if first.is_alphabetic() {
            while let Some(c) = text[i..].chars().next() {
                if c.is_alphabetic() || c == '\'' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        } else if first.is_numeric() {
            while let Some(c) = text[i..].chars().next() {
                if c.is_numeric() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        } else if first.is_whitespace() {
            while let Some(c) = text[i..].chars().next() {
                if c.is_whitespace() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
        } else {
            i += first.len_utf8();
        }
        if i > start {
            out.push(&text[start..i]);
        } else {
            break;
        }
    }
    out
}

impl Tokenizer {
    pub fn from_json(json: &str) -> Result<Self, SpeechError> {
        let bad = |m: &str| SpeechError::Model(format!("tokenizer.json: {m}"));
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| bad(&e.to_string()))?;
        let vocab = v["model"]["vocab"].as_object().ok_or_else(|| bad("no model.vocab"))?;
        let (byte_to_char, table) = byte_unicode_tables();
        let max = vocab.values().filter_map(|x| x.as_u64()).max().unwrap_or(0);
        if max > MAX_VOCAB_ID {
            return Err(bad("vocab id is too large"));
        }
        let max = usize::try_from(max).map_err(|_| bad("vocab id is too large"))?;
        let mut bytes = vec![Vec::new(); max + 1];
        let mut vocab_by_str = HashMap::with_capacity(vocab.len());
        for (tok, id) in vocab {
            let id_u64 = id.as_u64().ok_or_else(|| bad("vocab id"))?;
            let id_usize = id_u64 as usize;
            bytes[id_usize] = tok.chars().filter_map(|c| table.get(&c).copied()).collect();
            vocab_by_str.insert(tok.clone(), id_u64 as u32);
        }
        let merges = parse_merges(&v);
        let mut special = HashMap::new();
        let mut special_by_id = HashMap::new();
        for a in v["added_tokens"].as_array().ok_or_else(|| bad("no added_tokens"))? {
            let (Some(id), Some(c)) = (a["id"].as_u64(), a["content"].as_str()) else { continue };
            special.insert(c.to_string(), id as u32);
            special_by_id.insert(id as u32, c.to_string());
        }
        let get = |k: &str| special.get(k).copied();
        let need = |k: &str| get(k).ok_or_else(|| bad(&format!("no {k}")));
        let sot = need("<|startoftranscript|>")?;
        let translate = get("<|translate|>");
        let mut languages: Vec<(String, u32)> = special
            .iter()
            .filter(|(k, id)| **id > sot && translate.is_none_or(|t| **id < t) && k.len() >= 4 && k.starts_with("<|") && k.ends_with("|>"))
            .map(|(k, id)| (k[2..k.len() - 2].to_string(), *id))
            .collect();
        languages.sort_by_key(|x| x.1);
        Ok(Self {
            eot: need("<|endoftext|>")?,
            sot,
            transcribe: need("<|transcribe|>")?,
            translate,
            no_timestamps: need("<|notimestamps|>")?,
            no_speech: get("<|nospeech|>").or_else(|| get("<|nocaptions|>")),
            start_of_prev: get("<|startofprev|>"),
            timestamp_begin: need("<|0.00|>")?,
            languages,
            bytes,
            vocab_by_str,
            merges,
            byte_to_char,
            special,
            special_by_id,
        })
    }

    pub fn multilingual(&self) -> bool {
        !self.languages.is_empty()
    }

    pub fn language_token(&self, code: &str) -> Option<u32> {
        self.languages.iter().find(|(c, _)| c == code).map(|x| x.1)
    }

    /// The id of a special (added) token such as `<|en|>` or `<|nospeech|>`.
    pub fn special_id(&self, name: &str) -> Option<u32> {
        self.special.get(name).copied()
    }

    pub fn is_timestamp(&self, id: u32) -> bool {
        id >= self.timestamp_begin
    }

    /// Bytes of a regular token (empty for special tokens).
    pub fn token_bytes(&self, id: u32) -> &[u8] {
        if self.special_by_id.contains_key(&id) {
            return &[];
        }
        self.bytes.get(id as usize).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn decode(&self, ids: &[u32]) -> String {
        let b: Vec<u8> = ids.iter().flat_map(|&i| self.token_bytes(i).iter().copied()).collect();
        String::from_utf8_lossy(&b).into_owned()
    }

    /// Encode UTF-8 text into regular BPE token ids (at most `max_tokens`), for Whisper's
    /// `<|startofprev|>` initial prompt and custom vocabulary conditioning.
    pub fn encode(&self, text: &str, max_tokens: usize) -> Vec<u32> {
        if text.is_empty() || max_tokens == 0 {
            return Vec::new();
        }
        let end = (0..=text.len().min(MAX_PROMPT_BYTES)).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
        let bounded = &text[..end];
        let mut out = Vec::new();
        for piece in split_pretokens(bounded) {
            if out.len() >= max_tokens {
                break;
            }
            let encoded = self.encode_piece(piece);
            for id in encoded {
                if out.len() >= max_tokens {
                    break;
                }
                out.push(id);
            }
        }
        out
    }

    fn encode_piece(&self, piece: &str) -> Vec<u32> {
        let mut word: Vec<String> = piece.bytes().map(|b| self.byte_to_char[b as usize].to_string()).collect();
        if word.len() > 1 && !self.merges.is_empty() {
            // Bounded merge steps: each merge shrinks `word.len()` by at least 1.
            let max_steps = word.len();
            for _ in 0..max_steps {
                let mut best: Option<(usize, usize)> = None;
                for i in 0..word.len().saturating_sub(1) {
                    if let Some(&rank) = self.merges.get(&(word[i].clone(), word[i + 1].clone()))
                        && best.is_none_or(|(best_rank, _)| rank < best_rank)
                    {
                        best = Some((rank, i));
                    }
                }
                let Some((_, idx)) = best else { break };
                let right = word.remove(idx + 1);
                if let Some(left) = word.get_mut(idx) {
                    left.push_str(&right);
                }
            }
        }
        let mut ids = Vec::with_capacity(word.len());
        for sym in &word {
            if let Some(&id) = self.vocab_by_str.get(sym) {
                ids.push(id);
            } else {
                // Fallback byte-by-byte when a merge produced a token outside the vocabulary.
                for ch in sym.chars() {
                    let s = ch.to_string();
                    if let Some(&id) = self.vocab_by_str.get(&s) {
                        ids.push(id);
                    }
                }
            }
        }
        ids
    }

    /// Token ids that directly represent common spoken filler words (`um`, `uh`, `ah`, `er`,
    /// `hmm`, `mm`, `erm`, `umm`, `uhm`), used to ensure filler preservation does not suppress them.
    pub fn filler_token_ids(&self) -> Vec<u32> {
        const FILLERS: &[&str] = &[
            "um", " uh", " um", " ah", " er", " hmm", " mm", " erm", " umm", " uhm", "uh", "ah", "er", "hmm", "mm", "Um", "Uh", " Um", " Uh",
        ];
        let mut ids = Vec::new();
        for f in FILLERS {
            let key: String = f.bytes().map(|b| self.byte_to_char[b as usize]).collect();
            if let Some(&id) = self.vocab_by_str.get(&key) {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Ids of all special tokens that must never be sampled as text (everything special except
    /// end-of-text and the timestamps).
    pub fn non_text_specials(&self) -> Vec<u32> {
        self.special.values().copied().filter(|&id| id != self.eot && id < self.timestamp_begin).collect()
    }
}

/// Group text tokens into words: a token whose text starts with a space starts a new word;
/// punctuation-only tokens join the word before them (opening quotes/brackets the word after).
/// Returns (word text, token index range).
pub fn group_words(tok: &Tokenizer, ids: &[u32]) -> Vec<(String, std::ops::Range<usize>)> {
    let mut groups: Vec<(Vec<u8>, std::ops::Range<usize>)> = Vec::new();
    let mut pending_open: Option<(Vec<u8>, usize)> = None;
    for (i, &id) in ids.iter().enumerate() {
        let b = tok.token_bytes(id);
        if b.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(b);
        let trimmed = text.trim();
        let starts_space = b[0] == b' ';
        let punct = !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_punctuation() || "“”‘’«»¿¡…。，！？：、".contains(c));
        let opening = punct && trimmed.chars().all(|c| "\"'“‘¿¡([{«-".contains(c)) && starts_space;
        if opening {
            let start = pending_open.as_ref().map(|p| p.1).unwrap_or(i);
            let mut acc = pending_open.take().map(|p| p.0).unwrap_or_default();
            acc.extend_from_slice(b);
            pending_open = Some((acc, start));
            continue;
        }
        if let Some((mut pre, start)) = pending_open.take() {
            pre.extend_from_slice(b);
            groups.push((pre, start..i + 1));
            continue;
        }
        match groups.last_mut() {
            Some(g) if !starts_space => {
                g.0.extend_from_slice(b);
                g.1.end = i + 1;
            }
            Some(g) if punct => {
                // " ," style punctuation with a space still belongs to the previous word
                g.0.extend_from_slice(b);
                g.1.end = i + 1;
            }
            _ => groups.push((b.to_vec(), i..i + 1)),
        }
    }
    if let Some((pre, start)) = pending_open {
        groups.push((pre, start..ids.len()));
    }
    groups.into_iter().map(|(b, r)| (String::from_utf8_lossy(&b).trim().to_string(), r)).filter(|(t, _)| !t.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_table_covers_every_byte_once() {
        let (b2c, t) = byte_unicode_tables();
        assert_eq!(t.len(), 256);
        let mut seen: Vec<u8> = t.values().copied().collect();
        seen.sort_unstable();
        assert!(seen.iter().copied().eq(0..=255u8));
        assert_eq!(t.get(&'!'), Some(&b'!'));
        assert_eq!(t.get(&'\u{120}'), Some(&b' '));
        for b in 0..=255u8 {
            assert_eq!(t.get(&b2c[b as usize]), Some(&b));
        }
    }

    #[test]
    fn bpe_encode_applies_merges_and_round_trips_decode() {
        let json = r#"{"model":{"vocab":{"h":0,"i":1,"hi":2,"Ġ":3,"u":4,"m":5,"Ġu":6,"Ġum":7},"merges":["h i","Ġ u","Ġu m"]},"added_tokens":[
            {"id":50257,"content":"<|endoftext|>"},{"id":50258,"content":"<|startoftranscript|>"},
            {"id":50259,"content":"<|en|>"},{"id":50359,"content":"<|transcribe|>"},
            {"id":50361,"content":"<|startofprev|>"},{"id":50363,"content":"<|notimestamps|>"},{"id":50364,"content":"<|0.00|>"}]}"#;
        let tok = Tokenizer::from_json(json).unwrap();
        assert_eq!(tok.start_of_prev, Some(50361));
        let ids = tok.encode("hi um", 32);
        assert_eq!(ids, vec![2, 7]);
        assert_eq!(tok.decode(&ids), "hi um");
        assert_eq!(tok.encode("hi um", 1), vec![2]);
        assert!(tok.filler_token_ids().contains(&7));
    }

    #[test]
    fn a_three_character_special_token_is_not_sliced_as_a_language() {
        // `<|>` both starts with `<|` and ends with `|>`; slicing out its middle used to panic.
        let json = r#"{"model":{"vocab":{"a":0}},"added_tokens":[
            {"id":1,"content":"<|endoftext|>"},{"id":2,"content":"<|startoftranscript|>"},
            {"id":3,"content":"<|>"},{"id":4,"content":"<|en|>"},{"id":5,"content":"<|transcribe|>"},
            {"id":6,"content":"<|notimestamps|>"},{"id":7,"content":"<|0.00|>"}]}"#;
        let tok = Tokenizer::from_json(json).map_err(|e| e.to_string());
        assert!(tok.as_ref().is_ok_and(|t| t.language_token("en") == Some(4)), "{:?}", tok.err());
    }

    #[test]
    fn sparse_huge_vocab_id_is_rejected_before_allocation() {
        let json = format!(r#"{{"model":{{"vocab":{{"x":{}}}}},"added_tokens":[]}}"#, MAX_VOCAB_ID + 1);
        let error = match Tokenizer::from_json(&json) {
            Err(error) => error,
            Ok(_) => panic!("huge sparse vocabulary was accepted"),
        };
        assert!(error.to_string().contains("vocab id is too large"));
    }
}
