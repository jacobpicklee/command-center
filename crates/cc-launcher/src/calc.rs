//! `+ - * / % ^ ( )`, unary minus, decimals, `sqrt` and `pi`. Anything else gives no answer.

/// Each level of nesting costs a few stack frames, and a query can be 512 characters of "(".
const DEEPEST: u32 = 64;

/// The answer as text, if `query` is a calculation: it needs an operator or a function.
pub fn evaluate(query: &str) -> Option<String> {
    let mut p = Parser { rest: query.trim(), depth: 0, computes: false };
    let value = p.sum()?;
    (p.rest.is_empty() && p.computes && value.is_finite()).then(|| format(value))
}

struct Parser<'a> {
    rest: &'a str,
    depth: u32,
    computes: bool,
}

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn operator(&mut self, c: char) -> bool {
        let found = self.eat(c);
        self.computes |= found;
        found
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        loop {
            if self.operator('+') {
                value += self.product()?;
            } else if self.operator('-') {
                value -= self.product()?;
            } else {
                self.rest = self.rest.trim_start();
                return Some(value);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        loop {
            if self.operator('*') {
                value *= self.signed()?;
            } else if self.operator('/') {
                value /= self.signed()?;
            } else if self.operator('%') {
                value %= self.signed()?;
            } else {
                return Some(value);
            }
        }
    }

    /// A sign binds looser than `^`, so -2^2 is -4. Every recursion passes through here.
    fn signed(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return None;
        }
        let value = if self.eat('-') {
            -self.signed()?
        } else if self.eat('+') {
            self.signed()?
        } else {
            let base = self.value()?;
            if self.operator('^') { base.powf(self.signed()?) } else { base }
        };
        self.depth -= 1;
        Some(value)
    }

    fn value(&mut self) -> Option<f64> {
        if self.eat('(') {
            let value = self.sum()?;
            return self.eat(')').then_some(value);
        }
        let word = self.take(|c| c.is_ascii_alphabetic());
        if word.eq_ignore_ascii_case("pi") {
            return Some(std::f64::consts::PI);
        }
        if word.eq_ignore_ascii_case("sqrt") {
            self.computes = true;
            self.depth += 1;
            if self.depth > DEEPEST {
                return None;
            }
            let value = self.value()?.sqrt();
            self.depth -= 1;
            return Some(value);
        }
        if !word.is_empty() {
            return None;
        }
        self.take(|c| c.is_ascii_digit() || c == '.').parse().ok()
    }

    fn take(&mut self, wanted: impl Fn(char) -> bool) -> &str {
        self.rest = self.rest.trim_start();
        let end = self.rest.find(|c| !wanted(c)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }
}

/// Twelve significant digits and at most twelve decimals, which hides binary noise such as
/// 0.30000000000000004. Very large and very small numbers use an exponent.
fn format(value: f64) -> String {
    let size = value.abs();
    if value == 0.0 {
        return "0".into();
    }
    if !(1e-9..1e15).contains(&size) {
        let text = format!("{value:.11e}");
        let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        return format!("{}e{exponent}", trim(digits));
    }
    let decimals = (11 - size.log10().floor() as i32).clamp(0, 12) as usize;
    trim(&format!("{value:.decimals$}")).into()
}

fn trim(number: &str) -> &str {
    if number.contains('.') { number.trim_end_matches('0').trim_end_matches('.') } else { number }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(query: &str, answer: &str) {
        assert_eq!(evaluate(query).as_deref(), Some(answer), "{query}");
    }

    #[test]
    fn precedence_and_signs() {
        is("1+2*3", "7");
        is("(1+2)*3", "9");
        is("2^3^2", "512");
        is("-2^2", "-4");
        is("(-2)^2", "4");
        is("2^-2", "0.25");
        is("2 - -3", "5");
        is("7 % 4 * 2", "6");
        is("10/4", "2.5");
        is(" .5 * 4 ", "2");
    }

    #[test]
    fn functions() {
        is("sqrt(16)+1", "5");
        is("sqrt 16", "4");
        is("sqrt(2)^2", "2");
        is("2*pi", "6.28318530718");
        is("SQRT(PI^2)", "3.14159265359");
    }

    #[test]
    fn no_float_noise() {
        is("0.1+0.2", "0.3");
        is("(0.1+0.7)*10", "8");
        is("100.1-100", "0.1");
        is("1.1*3", "3.3");
        is("1/3", "0.333333333333");
        is("123456789*1000", "123456789000");
        is("2^100", "1.26765060023e30");
        is("1/3000000000", "3.33333333333e-10");
        is("5-5", "0");
        is("-0*1", "0");
    }

    #[test]
    fn everything_else_is_silent() {
        for query in [
            "",
            "5",
            "-5",
            "pi",
            "(5)",
            "c++",
            "1+",
            "1++",
            "(1+2",
            "1+2)",
            "2(3)",
            "2pi",
            "1.2.3+1",
            "50%",
            "1/0",
            "0%0",
            "sqrt(-1)",
            "sqrt",
            "discord",
            "e^2",
            "1,5+1",
            "windows 11",
            "7-zip",
        ] {
            assert_eq!(evaluate(query), None, "{query}");
        }
    }

    #[test]
    fn deep_nesting_is_refused_not_overflowed() {
        for open in ["(", "-", "sqrt ", "2^", "sqrt("] {
            assert_eq!(evaluate(&format!("{}1", open.repeat(5000))), None, "{open}");
            assert_eq!(evaluate(&format!("1+{}", open.repeat(5000))), None, "{open}");
        }
        assert_eq!(evaluate(&format!("{}1+1{}", "(".repeat(40), ")".repeat(40))).as_deref(), Some("2"));
    }
}
