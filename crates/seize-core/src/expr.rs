//! Offsets as arithmetic: what Go to takes, and the CLI's `--offset` and
//! `--length`.
//!
//! - Numbers are decimal, or hex with `0x`, binary with `0b`, octal with
//!   `0o`; `_` may group digits. A decimal number may end in `k`, `m` or `g`
//!   for KiB, MiB or GiB (`4k` is 4096).
//! - `+ - * / %`, `<< >>`, `& |`, and parentheses, as in C.
//! - `here` (or `$`) is the cursor, `end` (or `size`) the length.
//! - An expression that starts with `+` or `-` is from the cursor: `+0x10`
//!   is sixteen bytes on, `-4` four back.
//!
//! Worked out in 128 bits, so only the answer has to be an offset.

use thiserror::Error;

/// Why an expression is not an offset.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ExprError {
    #[error("nothing to go to")]
    Empty,
    #[error("'{0}' is not a number, an operator or a name")]
    Unexpected(String),
    #[error("'{0}' is not a number")]
    BadNumber(String),
    #[error("the expression ends too soon")]
    Unfinished,
    #[error("a '(' is not closed")]
    Unclosed,
    #[error("division by zero")]
    DivideByZero,
    #[error("{0} is before the start")]
    Negative(i128),
    #[error("the number is too large")]
    TooLarge,
}

/// Where the cursor is and how long the file is: what `here` and `end`
/// stand for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub here: u64,
    pub end: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Num(i128),
    Op(&'static str),
    Open,
    Close,
}

/// The offset `input` stands for.
pub fn evaluate(input: &str, context: Context) -> Result<u64, ExprError> {
    let trimmed = input.trim();
    let relative = trimmed.starts_with('+') || trimmed.starts_with('-');
    let tokens = tokens(trimmed, context)?;
    if tokens.is_empty() {
        return Err(ExprError::Empty);
    }
    let mut parser = Parser { tokens, at: 0 };
    let mut value = parser.expr(0)?;
    if let Some(t) = parser.tokens.get(parser.at) {
        return Err(ExprError::Unexpected(match t {
            Token::Close => ")".into(),
            Token::Open => "(".into(),
            Token::Num(n) => n.to_string(),
            Token::Op(op) => (*op).into(),
        }));
    }
    if relative {
        value = value
            .checked_add(context.here as i128)
            .ok_or(ExprError::TooLarge)?;
    }
    if value < 0 {
        return Err(ExprError::Negative(value));
    }
    u64::try_from(value).map_err(|_| ExprError::TooLarge)
}

fn tokens(input: &str, context: Context) -> Result<Vec<Token>, ExprError> {
    const OPS: [&str; 9] = ["<<", ">>", "+", "-", "*", "/", "%", "&", "|"];
    let mut out = Vec::new();
    let mut rest = input;
    'next: while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if c == '(' || c == ')' {
            out.push(if c == '(' { Token::Open } else { Token::Close });
            rest = &rest[1..];
            continue;
        }
        if c == '$' {
            out.push(Token::Num(context.here as i128));
            rest = &rest[1..];
            continue;
        }
        for op in OPS {
            if let Some(after) = rest.strip_prefix(op) {
                out.push(Token::Op(op));
                rest = after;
                continue 'next;
            }
        }
        let word_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        if word_len == 0 {
            return Err(ExprError::Unexpected(c.to_string()));
        }
        let word = &rest[..word_len];
        rest = &rest[word_len..];
        out.push(Token::Num(match word.to_ascii_lowercase().as_str() {
            "here" => context.here as i128,
            "end" | "size" => context.end as i128,
            _ if c.is_ascii_digit() => number(word)?,
            _ => return Err(ExprError::Unexpected(word.to_string())),
        }));
    }
    Ok(out)
}

fn number(word: &str) -> Result<i128, ExprError> {
    let bad = || ExprError::BadNumber(word.to_string());
    let lower = word.to_ascii_lowercase().replace('_', "");
    let (digits, radix, scale) = if let Some(d) = lower.strip_prefix("0x") {
        (d, 16, 1)
    } else if let Some(d) = lower.strip_prefix("0b") {
        (d, 2, 1)
    } else if let Some(d) = lower.strip_prefix("0o") {
        (d, 8, 1)
    } else if let Some(d) = lower.strip_suffix('k') {
        (d, 10, 1 << 10)
    } else if let Some(d) = lower.strip_suffix('m') {
        (d, 10, 1 << 20)
    } else if let Some(d) = lower.strip_suffix('g') {
        (d, 10, 1 << 30)
    } else {
        (lower.as_str(), 10, 1)
    };
    if digits.is_empty() {
        return Err(bad());
    }
    let value = u64::from_str_radix(digits, radix).map_err(|e| {
        if matches!(e.kind(), std::num::IntErrorKind::PosOverflow) {
            ExprError::TooLarge
        } else {
            bad()
        }
    })?;
    Ok(value as i128 * scale)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

/// How tightly each operator binds, as in C.
fn precedence(op: &str) -> u8 {
    match op {
        "|" => 1,
        "&" => 2,
        "<<" | ">>" => 3,
        "+" | "-" => 4,
        _ => 5,
    }
}

impl Parser {
    fn expr(&mut self, min: u8) -> Result<i128, ExprError> {
        let mut left = self.unary()?;
        while let Some(Token::Op(op)) = self.tokens.get(self.at).cloned() {
            let p = precedence(op);
            if p <= min {
                break;
            }
            self.at += 1;
            let right = self.expr(p)?;
            left = apply(op, left, right)?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<i128, ExprError> {
        match self.tokens.get(self.at).cloned() {
            Some(Token::Op("-")) => {
                self.at += 1;
                Ok(-self.unary()?)
            }
            Some(Token::Op("+")) => {
                self.at += 1;
                self.unary()
            }
            Some(Token::Num(n)) => {
                self.at += 1;
                Ok(n)
            }
            Some(Token::Open) => {
                self.at += 1;
                let value = self.expr(0)?;
                match self.tokens.get(self.at) {
                    Some(Token::Close) => {
                        self.at += 1;
                        Ok(value)
                    }
                    _ => Err(ExprError::Unclosed),
                }
            }
            Some(Token::Close) => Err(ExprError::Unexpected(")".into())),
            Some(Token::Op(op)) => Err(ExprError::Unexpected(op.into())),
            None => Err(ExprError::Unfinished),
        }
    }
}

fn apply(op: &str, a: i128, b: i128) -> Result<i128, ExprError> {
    let too_large = ExprError::TooLarge;
    match op {
        "+" => a.checked_add(b).ok_or(too_large),
        "-" => a.checked_sub(b).ok_or(too_large),
        "*" => a.checked_mul(b).ok_or(too_large),
        "/" => a.checked_div(b).ok_or(ExprError::DivideByZero),
        "%" => a.checked_rem(b).ok_or(ExprError::DivideByZero),
        "&" => Ok(a & b),
        "|" => Ok(a | b),
        "<<" => u32::try_from(b)
            .ok()
            .filter(|&s| s < 64)
            .and_then(|s| a.checked_shl(s))
            .ok_or(too_large),
        ">>" => u32::try_from(b)
            .ok()
            .filter(|&s| s < 128)
            .map(|s| a >> s)
            .ok_or(too_large),
        _ => unreachable!("every operator is in OPS"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(input: &str) -> Result<u64, ExprError> {
        evaluate(
            input,
            Context {
                here: 0x100,
                end: 0x1000,
            },
        )
    }

    #[test]
    fn numbers() {
        assert_eq!(at("42"), Ok(42));
        assert_eq!(at("0x2A"), Ok(42));
        assert_eq!(at("0b101010"), Ok(42));
        assert_eq!(at("0o52"), Ok(42));
        assert_eq!(at("1_000"), Ok(1000));
        assert_eq!(at("4k"), Ok(4096));
        assert_eq!(at("2m"), Ok(2 << 20));
        assert_eq!(at("0xffffffffffffffff"), Ok(u64::MAX));
    }

    #[test]
    fn arithmetic_binds_as_in_c() {
        assert_eq!(at("0x200 + 4*3"), Ok(0x20c));
        assert_eq!(at("(0x200 + 4)*3"), Ok(0x60c));
        assert_eq!(at("1 << 4 + 1"), Ok(32));
        assert_eq!(at("0xff & 0x0f | 0x100"), Ok(0x10f));
        assert_eq!(at("10 - 2 - 3"), Ok(5));
        assert_eq!(at("end - 16"), Ok(0xff0));
        assert_eq!(at("here * 2"), Ok(0x200));
        assert_eq!(at("$ + 1"), Ok(0x101));
    }

    #[test]
    fn a_leading_sign_is_from_the_cursor() {
        assert_eq!(at("+0x10"), Ok(0x110));
        assert_eq!(at("-1"), Ok(0xff));
        assert_eq!(at("-0x101"), Err(ExprError::Negative(-1)));
    }

    #[test]
    fn mistakes_say_what_is_wrong() {
        assert_eq!(at(""), Err(ExprError::Empty));
        assert_eq!(at("1 +"), Err(ExprError::Unfinished));
        assert_eq!(at("(1 + 2"), Err(ExprError::Unclosed));
        assert_eq!(at("1 / 0"), Err(ExprError::DivideByZero));
        assert_eq!(at("0xg"), Err(ExprError::BadNumber("0xg".into())));
        assert_eq!(at("cursor"), Err(ExprError::Unexpected("cursor".into())));
        assert_eq!(at("1 2"), Err(ExprError::Unexpected("2".into())));
        assert_eq!(at("0x1_0000_0000_0000_0000"), Err(ExprError::TooLarge));
        assert_eq!(at("1 # 2"), Err(ExprError::Unexpected("#".into())));
    }
}
