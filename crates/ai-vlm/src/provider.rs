//! The recognizer protocol and its deterministic test double.
//!
//! A recognizer is deliberately small: image bytes plus an instruction go in, text comes out.
//! Table OCR asks for one JSON object, handwriting-math asks for one LaTeX expression, and a
//! caption asks for prose — the same adapter and the same consent/model policy serve all three.

use std::collections::VecDeque;
use std::sync::Mutex;

use crate::error::VlmError;
use crate::request::{MAX_ANSWER_CHARS, VisionRequest, clean_text};

/// The instruction for table OCR. The reply is a JSON object with a header flag and rectangular
/// rows so a caller never has to guess where a cell began.
pub const TABLE_PROMPT: &str = "Transcribe the table in this image. Reply with ONLY a JSON object, no prose and no markdown fence: \
{\"headerDetected\": true|false, \"rows\": [[\"cell\", \"cell\"], ...]}. Keep one array per visual row, keep empty cells as \"\", and do not \
invent rows, columns or values that are not visible. If the image has no table, return {\"headerDetected\": false, \"rows\": []}.";

/// The instruction for handwritten mathematics. The reply is one LaTeX expression, suitable for
/// an equation object, with no delimiters, prose or markdown.
pub const MATH_PROMPT: &str = "Transcribe the handwritten mathematics in this image as one LaTeX expression. Reply with ONLY the LaTeX, \
no prose, no markdown fence and no surrounding $ delimiters. Use \\frac, \\sqrt, ^ and _ exactly as the writing shows. If nothing legible \
is written, reply with an empty string.";

/// What a vision backend must implement. `Send + Sync` so an app can keep one loaded model in an
/// `Arc` and call it from wherever the command runs.
pub trait Recognizer: Send + Sync {
    /// A short label for a status line ("local Qwen3-VL 2B", "OpenAI-compatible").
    fn name(&self) -> String;

    /// True when this adapter's endpoint policy keeps the image bytes on this machine.
    ///
    /// `LocalVlm` and a loopback `OpenAiVision` use the built-in transport, which disables
    /// environment proxies and redirects for a loopback URL. When an app supplies its own
    /// `HttpClient`, that transport is responsible for keeping loopback traffic on this machine;
    /// this flag describes the endpoint the adapter was given, not what the injected transport
    /// does.
    fn is_local(&self) -> bool;

    /// Answer one instruction. Implementations validate the request before doing any work and
    /// bound the answer with [`clean_text`]/[`MAX_ANSWER_CHARS`].
    fn recognize(&self, request: &VisionRequest<'_>) -> Result<String, VlmError>;
}

/// A recognizer that answers from a fixed script. Deterministic, offline, and useful for tests
/// and for a host without a model: the same input always produces the same output, and running
/// out of scripted answers is an error rather than an invented answer.
pub struct FakeRecognizer {
    answers: Mutex<VecDeque<String>>,
    fallback: Option<String>,
    local: bool,
}

impl FakeRecognizer {
    /// Repeat one answer for every request. An empty answer is a present answer that the real
    /// adapters refuse as [`VlmError::BadResponse`], never exhaustion.
    pub fn new(answer: impl Into<String>) -> Self {
        Self { answers: Mutex::new(VecDeque::new()), fallback: Some(answer.into()), local: true }
    }

    /// Answer the first request with the first string, the second with the second, and so on;
    /// a request past the script is [`VlmError::Unavailable`].
    pub fn scripted<I, S>(answers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self { answers: Mutex::new(answers.into_iter().map(Into::into).collect()), fallback: None, local: true }
    }

    /// Mark the fake as a remote provider for UI and policy tests.
    pub fn remote(mut self) -> Self {
        self.local = false;
        self
    }
}

impl Recognizer for FakeRecognizer {
    fn name(&self) -> String {
        "deterministic fake recognizer".into()
    }

    fn is_local(&self) -> bool {
        self.local
    }

    fn recognize(&self, request: &VisionRequest<'_>) -> Result<String, VlmError> {
        request.validate()?;
        let mut answers = self.answers.lock().map_err(|_| VlmError::Unavailable("the fake recognizer's script was poisoned".into()))?;
        // Only an absent answer is exhaustion: an empty string that was actually scripted or set
        // as the fallback is model output and reaches the same empty-answer check as a real
        // backend.
        let Some(answer) = answers.pop_front().or_else(|| self.fallback.clone()) else {
            return Err(VlmError::Unavailable("the fake recognizer has no answer left".into()));
        };
        // Same rule as the real adapter: an answer past the limit is refused, not truncated.
        if answer.chars().count() > MAX_ANSWER_CHARS {
            return Err(VlmError::BadResponse(format!("the answer is longer than {MAX_ANSWER_CHARS} characters")));
        }
        let cleaned = clean_text(&answer, MAX_ANSWER_CHARS);
        if cleaned.is_empty() {
            return Err(VlmError::BadResponse("the model returned an empty answer".into()));
        }
        Ok(cleaned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1];

    fn request() -> VisionRequest<'static> {
        VisionRequest { image: PNG, media_type: "image/png", prompt: "read the table" }
    }

    #[test]
    fn an_answer_past_the_character_limit_is_refused_like_a_real_backend() {
        let fake = FakeRecognizer::new("x".repeat(MAX_ANSWER_CHARS + 1));
        assert!(matches!(fake.recognize(&request()), Err(VlmError::BadResponse(_))));
        let at_limit = FakeRecognizer::new("x".repeat(MAX_ANSWER_CHARS));
        assert_eq!(at_limit.recognize(&request()).expect("an answer at the limit is accepted").chars().count(), MAX_ANSWER_CHARS);
    }

    #[test]
    fn an_empty_answer_is_a_bad_response_not_exhaustion() {
        let preset = FakeRecognizer::new("");
        assert!(matches!(preset.recognize(&request()), Err(VlmError::BadResponse(_))));
        assert!(matches!(preset.recognize(&request()), Err(VlmError::BadResponse(_))), "a repeated empty preset never runs out");
        let scripted = FakeRecognizer::scripted([""]);
        assert!(matches!(scripted.recognize(&request()), Err(VlmError::BadResponse(_))), "a scripted empty string is model output");
        assert!(matches!(scripted.recognize(&request()), Err(VlmError::Unavailable(_))), "past the script is exhaustion");
    }

    #[test]
    fn a_whitespace_only_answer_is_refused_like_a_real_backend() {
        let fake = FakeRecognizer::new(" \n\t");
        assert!(matches!(fake.recognize(&request()), Err(VlmError::BadResponse(_))));
    }

    #[test]
    fn an_exhausted_script_is_an_error() {
        let fake = FakeRecognizer::scripted(["one"]);
        assert_eq!(fake.recognize(&request()).expect("first"), "one");
        assert!(matches!(fake.recognize(&request()), Err(VlmError::Unavailable(_))));
    }
}
