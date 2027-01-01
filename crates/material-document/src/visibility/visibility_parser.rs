/// Deepest nesting a condition may use; deeper text counts as unreadable.
const MAX_DEPTH: usize = 64;
/// Longest condition read; longer text counts as unreadable.
const MAX_LEN: usize = 4096;

pub(super) struct VisibilityParser<'a> {
    text: &'a [u8],
    position: usize,
    value: &'a dyn Fn(&str) -> Option<f64>,
    depth: usize,
}

impl VisibilityParser<'_> {
    pub(super) fn evaluate(condition: &str, value: impl Fn(&str) -> Option<f64>) -> Option<bool> {
        let condition = condition.trim();
        if condition.is_empty() {
            return Some(true);
        }

        if condition.len() > MAX_LEN {
            return None;
        }

        let mut parser = VisibilityParser { text: condition.as_bytes(), position: 0, value: &value, depth: 0 };
        let result = parser.or()?;
        parser.end().then_some(result != 0.0)
    }

    fn skip(&mut self) {
        while self.text.get(self.position).is_some_and(u8::is_ascii_whitespace) {
            self.position += 1;
        }
    }

    fn end(&mut self) -> bool {
        self.skip();
        self.position == self.text.len()
    }

    fn eat(&mut self, token: &str) -> bool {
        self.skip();
        if self.text[self.position..].starts_with(token.as_bytes()) {
            self.position += token.len();
            true
        } else {
            false
        }
    }

    fn nested<T>(&mut self, inner: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= MAX_DEPTH {
            return None;
        }

        self.depth += 1;
        let result = inner(self);
        self.depth -= 1;
        result
    }

    fn or(&mut self) -> Option<f64> {
        self.nested(|parser| {
            let mut left = parser.and()?;
            while parser.eat("||") {
                let right = parser.and()?;
                left = truth(left != 0.0 || right != 0.0);
            }
            Some(left)
        })
    }

    fn and(&mut self) -> Option<f64> {
        let mut left = self.comparison()?;
        while self.eat("&&") {
            let right = self.comparison()?;
            left = truth(left != 0.0 && right != 0.0);
        }

        Some(left)
    }

    fn comparison(&mut self) -> Option<f64> {
        let left = self.sum()?;
        for (token, test) in
            [("==", f64::eq as fn(&f64, &f64) -> bool), ("!=", f64::ne), ("<=", f64::le), (">=", f64::ge), ("<", f64::lt), (">", f64::gt)]
        {
            if self.eat(token) {
                let right = self.sum()?;
                return Some(truth(test(&left, &right)));
            }
        }

        Some(left)
    }

    fn sum(&mut self) -> Option<f64> {
        let mut left = self.product()?;
        loop {
            if self.eat("+") {
                left += self.product()?;
            } else if self.eat("-") {
                left -= self.product()?;
            } else {
                return left.is_finite().then_some(left);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut left = self.unary()?;
        loop {
            if self.eat("*") {
                left *= self.unary()?;
            } else if self.eat("/") {
                left /= self.unary()?;
            } else {
                return Some(left);
            }
        }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat("-") {
            return self.nested(|parser| parser.unary().map(|value| -value));
        }

        if self.eat("!") {
            return self.nested(|parser| parser.unary().map(|value| truth(value == 0.0)));
        }

        self.atom().filter(|value| value.is_finite())
    }

    fn atom(&mut self) -> Option<f64> {
        self.skip();
        if self.eat("(") {
            let value = self.or()?;
            return self.eat(")").then_some(value);
        }

        if self.eat("true") {
            return Some(1.0);
        }

        if self.eat("false") {
            return Some(0.0);
        }

        if self.eat("input") {
            let name = if self.eat("[") {
                self.skip();
                let quote = *self.text.get(self.position)?;
                if quote != b'"' && quote != b'\'' {
                    return None;
                }

                self.position += 1;
                let start = self.position;
                while *self.text.get(self.position)? != quote {
                    self.position += 1;
                }
                let name = std::str::from_utf8(&self.text[start..self.position]).ok()?;
                self.position += 1;
                if !self.eat("]") {
                    return None;
                }

                name
            } else if self.eat(".") {
                let start = self.position;
                while self.text.get(self.position).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                    self.position += 1;
                }
                std::str::from_utf8(&self.text[start..self.position]).ok().filter(|name| !name.is_empty())?
            } else {
                return None;
            };

            return (self.value)(name);
        }

        let start = self.position;
        while self.text.get(self.position).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.position += 1;
        }
        std::str::from_utf8(&self.text[start..self.position]).ok()?.parse().ok()
    }
}

fn truth(value: bool) -> f64 {
    if value { 1.0 } else { 0.0 }
}
