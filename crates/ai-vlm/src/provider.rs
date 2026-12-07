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

    /// True when the image bytes stay on this machine.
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
    fallback: String,
    local: bool,
}

impl FakeRecognizer {
    /// Repeat one answer for every request.
    pub fn new(answer: impl Into<String>) -> Self {
        Self { answers: Mutex::new(VecDeque::new()), fallback: answer.into(), local: true }
    }

    /// Answer the first request with the first string, the second with the second, and so on;
    /// a request past the script is [`VlmError::Unavailable`].
    pub fn scripted<I, S>(answers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self { answers: Mutex::new(answers.into_iter().map(Into::into).collect()), fallback: String::new(), local: true }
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
        let answer = answers.pop_front().unwrap_or_else(|| self.fallback.clone());
        if answer.is_empty() {
            return Err(VlmError::Unavailable("the fake recognizer has no answer left".into()));
        }
        Ok(clean_text(&answer, MAX_ANSWER_CHARS))
    }
}
