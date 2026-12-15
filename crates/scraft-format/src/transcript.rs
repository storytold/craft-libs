//! Words recognised in the session's audio: one transcript per source, timed in the source.
//!
//! Timing words in the source rather than on the timeline keeps them on the audio they were
//! heard in: moving, trimming or copying a clip needs no change here, and any clip playing that
//! source can show the words inside its window.

use crate::soundcraft_time::{MAX_POSITION, Samples};
use crate::{SourceId, truncate_chars};

/// The recognised words of one audio source.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Transcript {
    pub source: SourceId,
    /// The stretches of the source that were transcribed, sorted and not overlapping. A
    /// stretch with no words in it had no speech; a part of the source outside every stretch
    /// was not transcribed.
    pub spans: Vec<TranscriptSpan>,
    /// The words, sorted by start; each lies inside one of `spans`.
    pub words: Vec<TranscriptWord>,
}

/// A transcribed stretch of a source and what transcribed it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TranscriptSpan {
    /// Where the stretch starts in the source (samples).
    pub start: Samples,
    /// Where it ends (samples, exclusive, > `start`).
    pub end: Samples,
    /// The speech model's id, such as `whisper-base`.
    #[serde(default)]
    pub model: String,
    /// The spoken language the model found or was given, as a code such as `en`.
    #[serde(default)]
    pub language: String,
}

/// One recognised word.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TranscriptWord {
    /// Where the word starts in the source (samples).
    pub start: Samples,
    /// Where it ends (samples, exclusive, > `start`).
    pub end: Samples,
    pub text: String,
    /// How sure the model was, 0 to 1.
    #[serde(default = "full_confidence")]
    pub confidence: f32,
    /// The speaker the model told apart, numbered from 0 within the transcript.
    #[serde(default)]
    pub speaker: u32,
}

fn full_confidence() -> f32 {
    1.0
}

impl Transcript {
    /// Most words one transcript keeps: about 24 hours of fast speech.
    pub const MAX_WORDS: usize = 500_000;
    /// Most spans one transcript keeps.
    pub const MAX_SPANS: usize = 10_000;
    /// Longest word kept, in characters.
    pub const MAX_WORD_CHARS: usize = 64;
    /// Longest model id or language code kept, in characters.
    pub const MAX_LABEL_CHARS: usize = 64;

    /// The transcript repaired for a source of `frames` frames, or `None` when no span is left.
    ///
    /// Spans are cut to the source, empty ones dropped, and overlapping ones merged (the
    /// earlier span's model and language are kept); spans that only meet stay apart. Words are cut
    /// to the source and dropped when empty, outside every span, or without text; confidence is
    /// clamped to 0..=1.
    pub fn sanitized(mut self, frames: u64) -> Option<Transcript> {
        let frames = Samples::try_from(frames).unwrap_or(MAX_POSITION).min(MAX_POSITION);
        let fit = |start: &mut Samples, end: &mut Samples| {
            *start = (*start).max(0);
            *end = (*end).min(frames);
            *start < *end
        };
        self.spans.retain_mut(|s| fit(&mut s.start, &mut s.end));
        self.spans.sort_by_key(|s| s.start);
        let mut spans: Vec<TranscriptSpan> = Vec::with_capacity(self.spans.len());
        for mut span in self.spans {
            truncate_chars(&mut span.model, Self::MAX_LABEL_CHARS);
            truncate_chars(&mut span.language, Self::MAX_LABEL_CHARS);
            match spans.last_mut() {
                Some(last) if span.start < last.end => last.end = last.end.max(span.end),
                _ => spans.push(span),
            }
        }
        spans.truncate(Self::MAX_SPANS);
        if spans.is_empty() {
            return None;
        }
        self.words.retain_mut(|w| {
            truncate_chars(&mut w.text, Self::MAX_WORD_CHARS);
            w.confidence = if w.confidence.is_finite() { w.confidence.clamp(0.0, 1.0) } else { 0.0 };
            // the spans are sorted and apart, so only the last one starting at or before the word can hold it
            fit(&mut w.start, &mut w.end) && !w.text.trim().is_empty() && {
                let next = spans.partition_point(|s| s.start <= w.start);
                next > 0 && w.end <= spans[next - 1].end
            }
        });
        self.words.sort_by_key(|w| (w.start, w.end));
        self.words.truncate(Self::MAX_WORDS);
        Some(Transcript { source: self.source, spans, words: self.words })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: Samples, end: Samples) -> TranscriptSpan {
        TranscriptSpan { start, end, model: "whisper-base".into(), language: "en".into() }
    }

    fn word(start: Samples, end: Samples, text: &str) -> TranscriptWord {
        TranscriptWord { start, end, text: text.into(), confidence: 0.9, speaker: 0 }
    }

    fn transcript(spans: Vec<TranscriptSpan>, words: Vec<TranscriptWord>) -> Transcript {
        Transcript { source: SourceId(1), spans, words }
    }

    #[test]
    fn a_transcript_inside_its_source_is_kept_as_it_is() {
        let t = transcript(vec![span(0, 500), span(600, 900)], vec![word(10, 40, "Please"), word(620, 700, "stop")]);
        assert_eq!(t.clone().sanitized(1000), Some(t));
    }

    #[test]
    fn spans_are_cut_to_the_source_merged_where_they_overlap_and_dropped_when_empty() {
        let other = TranscriptSpan { model: "whisper-small".into(), language: "fr".into(), ..span(300, 350) };
        let t = transcript(vec![span(800, 1200), span(-50, 100), span(50, 300), span(400, 400), other.clone()], vec![]);
        let spans = t.sanitized(1000).map(|t| t.spans).unwrap_or_default();
        let bounds = spans.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>();
        assert_eq!(bounds, vec![(0, 300), (300, 350), (800, 1000)], "spans that only meet stay apart");
        assert_eq!(spans[1], other, "a span that only meets the one before keeps its own model and language");
        assert_eq!(transcript(vec![span(1000, 1200), span(5, 5)], vec![]).sanitized(1000), None);
    }

    #[test]
    fn words_outside_the_spans_or_without_text_are_dropped_and_the_rest_sorted() {
        let t = transcript(
            vec![span(0, 100), span(200, 300)],
            vec![
                word(250, 280, "late"),
                word(120, 150, "between"),
                word(10, 20, " "),
                word(30, 30, "empty"),
                word(5, 25, "early"),
                word(290, 320, "over"),
            ],
        );
        let texts = t.sanitized(1000).map(|t| t.words.iter().map(|w| w.text.clone()).collect::<Vec<_>>());
        assert_eq!(texts, Some(vec!["early".to_string(), "late".to_string()]));
    }

    #[test]
    fn confidence_and_long_text_are_brought_into_range() {
        let long = "a".repeat(Transcript::MAX_WORD_CHARS + 10);
        let mut words = vec![word(0, 10, &long), word(10, 20, "b"), word(20, 30, "c")];
        words[1].confidence = f32::NAN;
        words[2].confidence = 3.0;
        let back = transcript(vec![span(0, 100)], words).sanitized(1000).map(|t| t.words).unwrap_or_default();
        assert_eq!(back.iter().map(|w| w.confidence).collect::<Vec<_>>(), vec![0.9, 0.0, 1.0]);
        assert_eq!(back[0].text.chars().count(), Transcript::MAX_WORD_CHARS);
    }

    #[test]
    fn a_word_saved_without_confidence_reads_back_as_certain() {
        let w: TranscriptWord = serde_json::from_str(r#"{"start":0,"end":10,"text":"hi"}"#).unwrap();
        assert_eq!((w.confidence, w.speaker), (1.0, 0));
    }
}
