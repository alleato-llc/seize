//! Kaitai Struct's expression language, parsed: what `size:`, `if:`,
//! `repeat-expr:`, `switch-on:` and value instances are written in.
//!
//! - Numbers: decimal, `0x` hex, `0b` binary, `0o` octal, `_` between
//!   digits; floats with a `.` or an exponent.
//! - Strings: `'raw'` or `"with \n escapes"`. `true` and `false`.
//! - `[1, 2, 3]` arrays (compared with byte arrays as bytes).
//! - Operators, loosest first: `?:`, `or`, `and`, `not`, comparisons,
//!   `|`, `^`, `&`, `<< >>`, `+ -`, `* / %`, unary `-` and `~`.
//! - Names (`len`, `_root`, `_parent`, `_io`, `_index`, `_`), enum values
//!   (`chunk_type::ihdr`), members (`header.len`), calls
//!   (`name.substring(0, 4)`), indexing (`table[2]`) and casts
//!   (`x.as<u4>`, which change nothing here).
//!
//! Evaluation needs the parsed fields, so it lives with the parser.

use thiserror::Error;

/// Why an expression is not one.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct KexprError(pub String);

fn fail<T>(message: impl Into<String>) -> Result<T, KexprError> {
    Err(KexprError(message.into()))
}

/// An operator of one operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Neg,
    BitNot,
    Not,
}

/// An operator of two operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Shl,
    Shr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

/// A parsed expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i128),
    Float(f64),
    Str(String),
    Bool(bool),
    /// A field, an instance, or one of `_root`, `_parent`, `_io`,
    /// `_index`, `_`.
    Name(String),
    /// `a::b::value`: `value` of the enum `a::b`.
    EnumValue {
        path: Vec<String>,
        value: String,
    },
    Array(Vec<Expr>),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Member(Box<Expr>, String),
    Call(Box<Expr>, String, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    /// `sizeof<t>` (bytes) or `bitsizeof<t>` (`bits`): the size a type
    /// always has.
    SizeOf {
        ty: String,
        bits: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Int(i128),
    Float(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
}

const OPS2: [&str; 7] = ["::", "<<", ">>", "==", "!=", "<=", ">="];
const OPS1: [&str; 19] = [
    "+", "-", "*", "/", "%", "&", "|", "^", "~", "<", ">", "?", ":", "(", ")", "[", "]", ",", ".",
];

/// An integer as Kaitai writes it: decimal, `0x`, `0b` or `0o`, with `_`
/// allowed between digits. `None` if it is not one or does not fit.
pub fn parse_int(text: &str) -> Option<i128> {
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let lower = text.to_ascii_lowercase();
    let (radix, digits) = if let Some(d) = lower.strip_prefix("0x") {
        (16, d)
    } else if let Some(d) = lower.strip_prefix("0b") {
        (2, d)
    } else if let Some(d) = lower.strip_prefix("0o") {
        (8, d)
    } else {
        (10, lower.as_str())
    };
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') {
        return None;
    }
    let digits: String = digits.chars().filter(|&c| c != '_').collect();
    let value = i128::from_str_radix(&digits, radix).ok()?;
    Some(if negative { -value } else { value })
}

fn tokens(input: &str) -> Result<Vec<Token>, KexprError> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            let prefixed =
                c == '0' && matches!(chars.get(i + 1), Some('x' | 'X' | 'b' | 'B' | 'o' | 'O'));
            if prefixed {
                i += 2;
            }
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                if !prefixed && matches!(chars[i], 'e' | 'E') {
                    break;
                }
                i += 1;
            }
            let mut float = false;
            if !prefixed
                && chars.get(i) == Some(&'.')
                && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())
            {
                float = true;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if !prefixed && matches!(chars.get(i), Some('e' | 'E')) {
                float = true;
                i += 1;
                if matches!(chars.get(i), Some('+' | '-')) {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let text: String = chars[start..i].iter().collect();
            if float {
                match text.replace('_', "").parse::<f64>() {
                    Ok(f) => out.push(Token::Float(f)),
                    Err(_) => return fail(format!("'{text}' is not a number")),
                }
            } else {
                match parse_int(&text) {
                    Some(n) => out.push(Token::Int(n)),
                    None => return fail(format!("'{text}' is not a number")),
                }
            }
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Token::Ident(chars[start..i].iter().collect()));
        } else if c == '\'' || c == '"' {
            i += 1;
            let mut text = String::new();
            loop {
                let Some(&d) = chars.get(i) else {
                    return fail("a string is not closed");
                };
                i += 1;
                if d == c {
                    break;
                }
                if d == '\\' && c == '"' {
                    let Some(&e) = chars.get(i) else {
                        return fail("a string is not closed");
                    };
                    i += 1;
                    text.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        // `\u00a3`: a code point, four hex digits.
                        'u' => {
                            let hex: String = chars.get(i..i + 4).unwrap_or(&[]).iter().collect();
                            let c = u32::from_str_radix(&hex, 16)
                                .ok()
                                .filter(|_| hex.len() == 4)
                                .and_then(char::from_u32);
                            let Some(c) = c else {
                                return fail("'\\u' needs four hex digits");
                            };
                            i += 4;
                            c
                        }
                        // `\0`, `\177`: octal, up to three digits.
                        '0'..='7' => {
                            let mut n = e.to_digit(8).unwrap_or(0);
                            for _ in 0..2 {
                                match chars.get(i).and_then(|d| d.to_digit(8)) {
                                    Some(d) => {
                                        n = n * 8 + d;
                                        i += 1;
                                    }
                                    None => break,
                                }
                            }
                            char::from_u32(n).unwrap_or('\0')
                        }
                        'a' => '\x07',
                        'b' => '\x08',
                        'e' => '\x1b',
                        'f' => '\x0c',
                        'v' => '\x0b',
                        '\\' | '"' | '\'' => e,
                        other => return fail(format!("'\\{other}' is not an escape")),
                    });
                } else {
                    text.push(d);
                }
            }
            out.push(Token::Str(text));
        } else {
            let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
            if let Some(op) = OPS2.iter().find(|&&op| op == two) {
                out.push(Token::Op(op));
                i += 2;
            } else if let Some(op) = OPS1.iter().find(|&&op| op.starts_with(c)) {
                out.push(Token::Op(op));
                i += 1;
            } else {
                return fail(format!("'{c}' is not an operator"));
            }
        }
    }
    Ok(out)
}

/// Parse `input` as an expression.
pub fn parse(input: &str) -> Result<Expr, KexprError> {
    let tokens = tokens(input)?;
    if tokens.is_empty() {
        return fail("the expression is empty");
    }
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.ternary()?;
    match parser.tokens.get(parser.at) {
        None => Ok(expr),
        Some(t) => fail(format!("{} is not expected here", describe(t))),
    }
}

fn describe(token: &Token) -> String {
    match token {
        Token::Int(n) => format!("'{n}'"),
        Token::Float(f) => format!("'{f}'"),
        Token::Str(s) => format!("'{s:?}'"),
        Token::Ident(s) => format!("'{s}'"),
        Token::Op(op) => format!("'{op}'"),
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Token::Op(o)) if *o == op) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, word: &str) -> bool {
        if matches!(self.peek(), Some(Token::Ident(w)) if w == word) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect_op(&mut self, op: &str) -> Result<(), KexprError> {
        if self.eat_op(op) {
            Ok(())
        } else {
            match self.peek() {
                Some(t) => fail(format!("expected '{op}', found {}", describe(t))),
                None => fail(format!("expected '{op}', the expression ends")),
            }
        }
    }

    fn ident(&mut self) -> Result<String, KexprError> {
        match self.peek().cloned() {
            Some(Token::Ident(name)) => {
                self.at += 1;
                Ok(name)
            }
            Some(t) => fail(format!("expected a name, found {}", describe(&t))),
            None => fail("expected a name, the expression ends"),
        }
    }

    fn ternary(&mut self) -> Result<Expr, KexprError> {
        let cond = self.or()?;
        if self.eat_op("?") {
            let yes = self.ternary()?;
            self.expect_op(":")?;
            let no = self.ternary()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(yes), Box::new(no)));
        }
        Ok(cond)
    }

    fn or(&mut self) -> Result<Expr, KexprError> {
        let mut left = self.and()?;
        while self.eat_word("or") {
            let right = self.and()?;
            left = Expr::Binary(Binary::Or, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, KexprError> {
        let mut left = self.not()?;
        while self.eat_word("and") {
            let right = self.not()?;
            left = Expr::Binary(Binary::And, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Expr, KexprError> {
        if self.eat_word("not") {
            return Ok(Expr::Unary(Unary::Not, Box::new(self.not()?)));
        }
        self.compare()
    }

    fn compare(&mut self) -> Result<Expr, KexprError> {
        let left = self.levels(0)?;
        let ops = [
            ("==", Binary::Eq),
            ("!=", Binary::Ne),
            ("<=", Binary::Le),
            (">=", Binary::Ge),
            ("<", Binary::Lt),
            (">", Binary::Gt),
        ];
        for (op, binary) in ops {
            if self.eat_op(op) {
                let right = self.levels(0)?;
                return Ok(Expr::Binary(binary, Box::new(left), Box::new(right)));
            }
        }
        Ok(left)
    }

    /// The binary levels from `|` to `* / %`, loosest first.
    fn levels(&mut self, level: usize) -> Result<Expr, KexprError> {
        const LEVELS: [&[(&str, Binary)]; 6] = [
            &[("|", Binary::BitOr)],
            &[("^", Binary::BitXor)],
            &[("&", Binary::BitAnd)],
            &[("<<", Binary::Shl), (">>", Binary::Shr)],
            &[("+", Binary::Add), ("-", Binary::Sub)],
            &[("*", Binary::Mul), ("/", Binary::Div), ("%", Binary::Rem)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.levels(level + 1)?;
        'outer: loop {
            for &(op, binary) in LEVELS[level] {
                if self.eat_op(op) {
                    let right = self.levels(level + 1)?;
                    left = Expr::Binary(binary, Box::new(left), Box::new(right));
                    continue 'outer;
                }
            }
            return Ok(left);
        }
    }

    fn unary(&mut self) -> Result<Expr, KexprError> {
        if self.eat_op("-") {
            return Ok(match self.unary()? {
                Expr::Int(n) => Expr::Int(-n),
                Expr::Float(f) => Expr::Float(-f),
                other => Expr::Unary(Unary::Neg, Box::new(other)),
            });
        }
        if self.eat_op("~") {
            return Ok(Expr::Unary(Unary::BitNot, Box::new(self.unary()?)));
        }
        if self.eat_op("+") {
            return self.unary();
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, KexprError> {
        let mut expr = self.primary()?;
        loop {
            if self.eat_op(".") {
                let name = self.ident()?;
                if name == "as" && self.eat_op("<") {
                    // A cast names a type; values here carry their own.
                    while !self.eat_op(">") {
                        if self.peek().is_none() {
                            return fail("'.as<' is not closed");
                        }
                        self.at += 1;
                    }
                } else if self.eat_op("(") {
                    let args = self.list(")")?;
                    expr = Expr::Call(Box::new(expr), name, args);
                } else {
                    expr = Expr::Member(Box::new(expr), name);
                }
            } else if self.eat_op("[") {
                let index = self.ternary()?;
                self.expect_op("]")?;
                expr = Expr::Index(Box::new(expr), Box::new(index));
            } else {
                return Ok(expr);
            }
        }
    }

    fn list(&mut self, close: &str) -> Result<Vec<Expr>, KexprError> {
        let mut items = Vec::new();
        if self.eat_op(close) {
            return Ok(items);
        }
        loop {
            items.push(self.ternary()?);
            if self.eat_op(close) {
                return Ok(items);
            }
            self.expect_op(",")?;
        }
    }

    fn primary(&mut self) -> Result<Expr, KexprError> {
        let Some(token) = self.peek().cloned() else {
            return fail("the expression ends too soon");
        };
        self.at += 1;
        match token {
            Token::Int(n) => Ok(Expr::Int(n)),
            Token::Float(f) => Ok(Expr::Float(f)),
            Token::Str(s) => Ok(Expr::Str(s)),
            Token::Ident(word) => match word.as_str() {
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                "sizeof" | "bitsizeof" => {
                    self.expect_op("<")?;
                    let mut ty = self.ident()?;
                    while self.eat_op("::") {
                        ty.push_str("::");
                        ty.push_str(&self.ident()?);
                    }
                    self.expect_op(">")?;
                    Ok(Expr::SizeOf {
                        ty,
                        bits: word == "bitsizeof",
                    })
                }
                "and" | "or" | "not" => fail(format!("'{word}' needs something before it")),
                _ => {
                    let mut path = vec![word];
                    while self.eat_op("::") {
                        path.push(self.ident()?);
                    }
                    if path.len() == 1 {
                        Ok(Expr::Name(path.remove(0)))
                    } else {
                        let value = path.pop().unwrap_or_default();
                        Ok(Expr::EnumValue { path, value })
                    }
                }
            },
            Token::Op("(") => {
                let inner = self.ternary()?;
                self.expect_op(")")?;
                Ok(inner)
            }
            Token::Op("[") => Ok(Expr::Array(self.list("]")?)),
            other => fail(format!("{} is not expected here", describe(&other))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(n: i128) -> Box<Expr> {
        Box::new(Expr::Int(n))
    }

    #[test]
    fn precedence_is_as_in_c() {
        assert_eq!(
            parse("1 + 2 * 3").unwrap(),
            Expr::Binary(
                Binary::Add,
                int(1),
                Box::new(Expr::Binary(Binary::Mul, int(2), int(3)))
            )
        );
        assert_eq!(
            parse("a == 1 and not b").unwrap(),
            Expr::Binary(
                Binary::And,
                Box::new(Expr::Binary(
                    Binary::Eq,
                    Box::new(Expr::Name("a".into())),
                    int(1)
                )),
                Box::new(Expr::Unary(Unary::Not, Box::new(Expr::Name("b".into()))))
            )
        );
    }

    #[test]
    fn numbers_in_every_base() {
        assert_eq!(parse("0x1_F").unwrap(), Expr::Int(31));
        assert_eq!(parse("0b101").unwrap(), Expr::Int(5));
        assert_eq!(parse("0o17").unwrap(), Expr::Int(15));
        assert_eq!(parse("-4").unwrap(), Expr::Int(-4));
        assert_eq!(parse("1.5").unwrap(), Expr::Float(1.5));
        assert_eq!(parse("1e3").unwrap(), Expr::Float(1000.0));
        assert_eq!(
            parse("0xffffffffffffffff").unwrap(),
            Expr::Int(u64::MAX as i128)
        );
    }

    #[test]
    fn enums_members_calls_and_casts() {
        assert_eq!(
            parse("chunk::kind::ihdr").unwrap(),
            Expr::EnumValue {
                path: vec!["chunk".into(), "kind".into()],
                value: "ihdr".into()
            }
        );
        assert_eq!(
            parse("_root.hdr.len.as<u4>").unwrap(),
            Expr::Member(
                Box::new(Expr::Member(
                    Box::new(Expr::Name("_root".into())),
                    "hdr".into()
                )),
                "len".into()
            )
        );
        assert_eq!(
            parse("s.substring(0, 2)").unwrap(),
            Expr::Call(
                Box::new(Expr::Name("s".into())),
                "substring".into(),
                vec![Expr::Int(0), Expr::Int(2)]
            )
        );
        assert_eq!(
            parse("a[1] ? 'x' : \"y\\n\"").unwrap(),
            Expr::Ternary(
                Box::new(Expr::Index(Box::new(Expr::Name("a".into())), int(1))),
                Box::new(Expr::Str("x".into())),
                Box::new(Expr::Str("y\n".into()))
            )
        );
    }

    #[test]
    fn bad_expressions_say_why() {
        assert!(parse("").is_err());
        assert!(parse("1 +").is_err());
        assert!(parse("(1").is_err());
        assert!(parse("'open").is_err());
        assert!(parse("1 2").is_err());
        assert!(parse("a $ b").is_err());
        assert_eq!(
            parse("bitsizeof<a::b>"),
            Ok(Expr::SizeOf {
                ty: "a::b".into(),
                bits: true
            })
        );
        assert!(parse("sizeof<u4").is_err());
        assert_eq!(parse(r#""\u00a3\101""#), Ok(Expr::Str("£A".into())));
        assert!(parse(r#""\u00g3""#).is_err());
        assert!(parse("0x").is_err());
    }
}
