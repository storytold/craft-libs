//! Word grouping is separate from structural interpretation. Only an
//! unquoted '[' at the start of a value can introduce an input chain.
use super::{Budget, MAX_TOKENS, Result, append, character, invalid, poll};

pub(super) enum Token {
    Word(String),
    Equal,
    Open,
    Close,
}

fn emit(out: &mut Vec<Token>, token: Token, budget: &mut Budget) -> Result<()> {
    if out.len() >= MAX_TOKENS {
        return Err(invalid("graph exceeds 2048 lexical items"));
    }
    append(out, token, budget)
}

#[derive(Default)]
struct Word {
    started: bool,
    key: Option<String>,
    text: String,
    closing: usize,
}

impl Word {
    fn add(&mut self, ch: char, budget: &mut Budget) -> Result<()> {
        self.started = true;
        // A nonempty fragment following ']' makes that bracket literal.
        for _ in 0..self.closing {
            character(&mut self.text, ']', budget)?;
        }
        self.closing = 0;
        if ch == '=' && self.key.is_none() {
            self.key = Some(std::mem::take(&mut self.text));
        } else {
            character(&mut self.text, ch, budget)?;
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Token>, budget: &mut Budget) -> Result<()> {
        let word = std::mem::take(self);
        if let Some(key) = word.key {
            emit(out, Token::Word(key), budget)?;
            emit(out, Token::Equal, budget)?;
        }
        if word.started {
            emit(out, Token::Word(word.text), budget)?;
        }
        for _ in 0..word.closing {
            emit(out, Token::Close, budget)?;
        }
        Ok(())
    }
}

pub(super) fn tokenize(raw: &str, budget: &mut Budget, keep: &dyn Fn() -> bool) -> Result<Vec<Token>> {
    let mut out = Vec::new();
    let mut word = Word::default();
    let mut quote = None;
    let mut comment = false;
    // '[' may finish a structural token without ending the logical shell word.
    let mut attached_opener = false;
    let mut chars = raw.chars();
    let mut count = 0usize;
    while let Some(ch) = chars.next() {
        if count.is_multiple_of(256) {
            poll(keep)?;
        }
        count += 1;
        if comment {
            comment = ch != '\n';
        } else if quote == Some(ch) {
            quote = None;
        } else if ch == '\\' && quote != Some('\'') {
            let escaped = chars.next().ok_or_else(|| invalid("unfinished graph escape"))?;
            if quote.is_none() && escaped == '\n' {
                continue;
            }
            if quote == Some('"') && !matches!(escaped, '"' | '\\' | '$' | '\x60' | '\n') {
                word.add('\\', budget)?;
            }
            word.add(escaped, budget)?;
        } else if quote.is_some() {
            word.add(ch, budget)?;
        } else {
            match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    if word.closing == 0 {
                        word.started = true;
                    }
                }
                '#' if !attached_opener && !word.started && word.closing == 0 => comment = true,
                ']' => word.closing += 1,
                '[' if word.text.is_empty() && word.closing == 0 => {
                    if word.key.is_none() {
                        return Err(invalid("graph input without a field"));
                    }
                    word.started = false;
                    word.finish(&mut out, budget)?;
                    emit(&mut out, Token::Open, budget)?;
                    attached_opener = true;
                }
                '{' if word.text.is_empty() => return Err(invalid("graph keyframe syntax is unsupported")),
                c if c.is_ascii_whitespace() => {
                    word.finish(&mut out, budget)?;
                    attached_opener = false;
                }
                _ => word.add(ch, budget)?,
            }
        }
    }
    if quote.is_some() {
        return Err(invalid("unclosed graph quote"));
    }
    word.finish(&mut out, budget)?;
    Ok(out)
}
