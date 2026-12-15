//! Finding bytes: a [`Needle`] made from hex (with `??` for any byte), from
//! text, or from text as UTF-16, looked for forwards or backwards through a
//! [`Buffer`] in windows, so a search never reads the whole file at once.

use std::ops::Range;

use memchr::memmem;

use crate::buffer::Buffer;

/// How much of the buffer one search window reads.
const WINDOW: u64 = 1 << 20;

/// How a search's text is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Query {
    /// Hex digits, any byte written `??`: `de ad ?? ef`, `DEAD??EF`,
    /// `0xde, 0xad`.
    #[default]
    Hex,
    /// The text's UTF-8 bytes.
    Text,
    /// The text as UTF-16, little-endian (Windows strings).
    Utf16,
}

impl Query {
    pub const ALL: [Query; 3] = [Query::Hex, Query::Text, Query::Utf16];

    pub fn name(self) -> &'static str {
        match self {
            Query::Hex => "Hex",
            Query::Text => "Text",
            Query::Utf16 => "UTF-16",
        }
    }
}

impl std::fmt::Display for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Why a search's text is not a search.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("nothing to find")]
    Empty,
    #[error("'{0}' is not a hex digit")]
    NotHex(char),
    #[error("an odd number of hex digits: each byte is two")]
    Odd,
    #[error("'?' stands for half a byte only as '??'")]
    HalfWildcard,
    #[error("a search of only '??' matches everywhere")]
    OnlyWildcards,
}

/// Bytes to look for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needle {
    bytes: Vec<u8>,
    /// For each byte, whether it has to match (`false` for `??`).
    fixed: Vec<bool>,
    /// Letters match either case (text searches only).
    fold: bool,
}

impl Needle {
    /// The needle `input` stands for, read as `query`. `ignore_case` is for
    /// text searches; hex is always exact.
    pub fn parse(query: Query, input: &str, ignore_case: bool) -> Result<Needle, PatternError> {
        match query {
            Query::Hex => Needle::hex(input),
            Query::Text => Needle::text(input, ignore_case),
            Query::Utf16 => Needle::utf16(input, ignore_case),
        }
    }

    /// Hex digits, with `??` for any byte. Spaces, commas and `0x` prefixes
    /// are ignored.
    pub fn hex(input: &str) -> Result<Needle, PatternError> {
        let digits = hex_digits(input)?;
        if digits.is_empty() {
            return Err(PatternError::Empty);
        }
        if digits.len() % 2 == 1 {
            return Err(PatternError::Odd);
        }
        let mut bytes = Vec::with_capacity(digits.len() / 2);
        let mut fixed = Vec::with_capacity(digits.len() / 2);
        for pair in digits.chunks(2) {
            match (pair[0], pair[1]) {
                (None, None) => {
                    bytes.push(0);
                    fixed.push(false);
                }
                (Some(hi), Some(lo)) => {
                    bytes.push(hi << 4 | lo);
                    fixed.push(true);
                }
                _ => return Err(PatternError::HalfWildcard),
            }
        }
        if !fixed.contains(&true) {
            return Err(PatternError::OnlyWildcards);
        }
        Ok(Needle {
            bytes,
            fixed,
            fold: false,
        })
    }

    /// The text's UTF-8 bytes.
    pub fn text(input: &str, ignore_case: bool) -> Result<Needle, PatternError> {
        Needle::exact(input.as_bytes().to_vec(), ignore_case)
    }

    /// The text as UTF-16, little-endian.
    pub fn utf16(input: &str, ignore_case: bool) -> Result<Needle, PatternError> {
        let bytes = input.encode_utf16().flat_map(u16::to_le_bytes).collect();
        Needle::exact(bytes, ignore_case)
    }

    /// Exactly `bytes`.
    pub fn bytes(bytes: Vec<u8>) -> Result<Needle, PatternError> {
        Needle::exact(bytes, false)
    }

    fn exact(bytes: Vec<u8>, fold: bool) -> Result<Needle, PatternError> {
        if bytes.is_empty() {
            return Err(PatternError::Empty);
        }
        let fixed = vec![true; bytes.len()];
        Ok(Needle { bytes, fixed, fold })
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Whether it is plain bytes, with no wildcard and no case to fold, so
    /// the fast substring search can look for it.
    fn plain(&self) -> bool {
        !self.fold && !self.fixed.contains(&false)
    }

    fn matches(&self, at: &[u8]) -> bool {
        self.bytes
            .iter()
            .zip(&self.fixed)
            .zip(at)
            .all(|((&want, &fixed), &got)| {
                !fixed || want == got || (self.fold && want.eq_ignore_ascii_case(&got))
            })
    }

    /// Every place in `hay` it matches, in order.
    fn all_in(&self, hay: &[u8]) -> Vec<usize> {
        if hay.len() < self.len() {
            return Vec::new();
        }
        if self.plain() {
            // `find_iter` skips matches that overlap one found; these count.
            let finder = memmem::Finder::new(&self.bytes);
            let mut out = Vec::new();
            let mut from = 0;
            while let Some(i) = finder.find(&hay[from..]) {
                out.push(from + i);
                from += i + 1;
            }
            return out;
        }
        (0..=hay.len() - self.len())
            .filter(|&i| self.matches(&hay[i..]))
            .collect()
    }

    fn first_in(&self, hay: &[u8]) -> Option<usize> {
        if hay.len() < self.len() {
            return None;
        }
        if self.plain() {
            return memmem::find(hay, &self.bytes);
        }
        (0..=hay.len() - self.len()).find(|&i| self.matches(&hay[i..]))
    }

    fn last_in(&self, hay: &[u8]) -> Option<usize> {
        if hay.len() < self.len() {
            return None;
        }
        if self.plain() {
            return memmem::rfind(hay, &self.bytes);
        }
        (0..=hay.len() - self.len())
            .rev()
            .find(|&i| self.matches(&hay[i..]))
    }
}

/// Each character of `input` as a hex digit, `None` for `?`.
fn hex_digits(input: &str) -> Result<Vec<Option<u8>>, PatternError> {
    let mut digits = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() || c == ',' => {}
            '0' if matches!(chars.peek(), Some('x' | 'X')) => {
                chars.next();
            }
            '?' => digits.push(None),
            c => match c.to_digit(16) {
                Some(d) => digits.push(Some(d as u8)),
                None => return Err(PatternError::NotHex(c)),
            },
        }
    }
    Ok(digits)
}

/// Bytes written as hex digits, as a paste or a `patch` gives them: the
/// same spelling as a hex [`Needle`], without wildcards.
pub fn parse_hex_bytes(input: &str) -> Result<Vec<u8>, PatternError> {
    let digits = hex_digits(input)?;
    if digits.iter().any(Option::is_none) {
        return Err(PatternError::NotHex('?'));
    }
    if digits.len() % 2 == 1 {
        return Err(PatternError::Odd);
    }
    Ok(digits
        .chunks(2)
        .map(|p| p[0].unwrap() << 4 | p[1].unwrap())
        .collect())
}

/// The first match that starts in `from..`, looking forwards.
pub fn find_forward(buffer: &Buffer, needle: &Needle, from: u64) -> Option<u64> {
    let len = buffer.len();
    let overlap = needle.len() as u64 - 1;
    let mut start = from;
    while start < len {
        let end = start.saturating_add(WINDOW + overlap).min(len);
        let hay = buffer.slice(start..end);
        if let Some(i) = needle.first_in(&hay) {
            return Some(start + i as u64);
        }
        if end == len {
            break;
        }
        start += WINDOW;
    }
    None
}

/// The last match that starts before `before`, looking backwards.
pub fn find_backward(buffer: &Buffer, needle: &Needle, before: u64) -> Option<u64> {
    let n = needle.len() as u64;
    let mut end = before
        .min(buffer.len())
        .saturating_add(n - 1)
        .min(buffer.len());
    loop {
        let start = end.saturating_sub(WINDOW + n - 1);
        let hay = buffer.slice(start..end);
        if let Some(i) = needle.last_in(&hay) {
            return Some(start + i as u64);
        }
        if start == 0 {
            return None;
        }
        end = start + n - 1;
    }
}

/// Which way to look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

/// A match, and whether the search went round the end to find it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub at: u64,
    pub wrapped: bool,
}

/// The next match after `from` (forwards) or before it (backwards),
/// going round the end of the buffer if there is none that way.
pub fn find(buffer: &Buffer, needle: &Needle, from: u64, direction: Direction) -> Option<Found> {
    match direction {
        Direction::Forward => find_forward(buffer, needle, from)
            .map(|at| Found { at, wrapped: false })
            .or_else(|| {
                find_forward(buffer, needle, 0)
                    .filter(|&at| at < from)
                    .map(|at| Found { at, wrapped: true })
            }),
        Direction::Backward => find_backward(buffer, needle, from)
            .map(|at| Found { at, wrapped: false })
            .or_else(|| {
                find_backward(buffer, needle, buffer.len())
                    .filter(|&at| at >= from)
                    .map(|at| Found { at, wrapped: true })
            }),
    }
}

/// Every match starting in `range`, up to `limit` of them; and whether
/// there were more.
pub fn find_all(
    buffer: &Buffer,
    needle: &Needle,
    range: Range<u64>,
    limit: usize,
) -> (Vec<u64>, bool) {
    let mut found = Vec::new();
    let n = needle.len() as u64;
    let len = range.end.min(buffer.len());
    let mut start = range.start;
    while start < len {
        let end = start.saturating_add(WINDOW + n - 1).min(len);
        let hay = buffer.slice(start..end);
        for i in needle.all_in(&hay) {
            let at = start + i as u64;
            // A match that starts in the overlap is the next window's.
            if at >= start + WINDOW {
                break;
            }
            if found.len() == limit {
                return (found, true);
            }
            found.push(at);
        }
        if end == len {
            break;
        }
        start += WINDOW;
    }
    (found, false)
}

/// The matches that overlap `range`, as ranges: what a view highlights
/// in the rows it shows.
pub fn matches_over(buffer: &Buffer, needle: &Needle, range: Range<u64>) -> Vec<Range<u64>> {
    let n = needle.len() as u64;
    let start = range.start.saturating_sub(n - 1);
    let end = range.end.saturating_add(n - 1).min(buffer.len());
    if start >= end {
        return Vec::new();
    }
    let hay = buffer.slice(start..end);
    let mut out: Vec<Range<u64>> = Vec::new();
    for i in needle.all_in(&hay) {
        let at = start + i as u64;
        // Overlapping matches (`aa` in `aaaa`) show as one run.
        match out.last_mut() {
            Some(last) if last.end >= at => last.end = at + n,
            _ => out.push(at..at + n),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_reads_the_usual_spellings() {
        let a = Needle::hex("de ad be ef").unwrap();
        assert_eq!(Needle::hex("DEADBEEF").unwrap(), a);
        assert_eq!(Needle::hex("0xde, 0xad, 0xbe, 0xef").unwrap(), a);
        assert_eq!(Needle::hex("de ?? ef").unwrap().fixed, [true, false, true]);
        assert_eq!(Needle::hex("dea"), Err(PatternError::Odd));
        assert_eq!(Needle::hex("d?"), Err(PatternError::HalfWildcard));
        assert_eq!(Needle::hex("????"), Err(PatternError::OnlyWildcards));
        assert_eq!(Needle::hex("zz"), Err(PatternError::NotHex('z')));
        assert_eq!(Needle::hex("  "), Err(PatternError::Empty));
    }

    #[test]
    fn wildcards_and_case() {
        let b = Buffer::from_bytes(b"xxABCyyAbCzzA_C".to_vec());
        let any = Needle::hex("41 ?? 43").unwrap();
        assert_eq!(find_all(&b, &any, 0..b.len(), 10).0, [2, 7, 12]);
        let folded = Needle::text("abc", true).unwrap();
        assert_eq!(find_all(&b, &folded, 0..b.len(), 10).0, [2, 7]);
        let exact = Needle::text("AbC", false).unwrap();
        assert_eq!(find_all(&b, &exact, 0..b.len(), 10).0, [7]);
    }

    #[test]
    fn utf16_is_little_endian() {
        let n = Needle::utf16("Hi", false).unwrap();
        assert_eq!(n.bytes, [b'H', 0, b'i', 0]);
    }

    #[test]
    fn finding_goes_round_the_end() {
        let b = Buffer::from_bytes(b"ab..ab..ab".to_vec());
        let n = Needle::text("ab", false).unwrap();
        let f = |from, d| find(&b, &n, from, d).unwrap();
        assert_eq!(
            f(1, Direction::Forward),
            Found {
                at: 4,
                wrapped: false
            }
        );
        assert_eq!(
            f(9, Direction::Forward),
            Found {
                at: 0,
                wrapped: true
            }
        );
        assert_eq!(
            f(4, Direction::Backward),
            Found {
                at: 0,
                wrapped: false
            }
        );
        assert_eq!(
            f(0, Direction::Backward),
            Found {
                at: 8,
                wrapped: true
            }
        );
        let none = Needle::text("zz", false).unwrap();
        assert_eq!(find(&b, &none, 0, Direction::Forward), None);
    }

    #[test]
    fn overlapping_matches_all_count() {
        let b = Buffer::from_bytes(b"aaaa".to_vec());
        let n = Needle::text("aa", false).unwrap();
        assert_eq!(find_all(&b, &n, 0..4, 10).0, [0, 1, 2]);
    }

    #[test]
    fn a_match_across_a_window_edge_is_found_once() {
        let mut bytes = vec![0u8; (WINDOW * 2 + 10) as usize];
        let at = WINDOW as usize - 2;
        bytes[at..at + 4].copy_from_slice(b"seiz");
        let b = Buffer::from_bytes(bytes);
        let n = Needle::text("seiz", false).unwrap();
        assert_eq!(find_all(&b, &n, 0..b.len(), 10), (vec![at as u64], false));
        assert_eq!(find_forward(&b, &n, 0), Some(at as u64));
        assert_eq!(find_backward(&b, &n, b.len()), Some(at as u64));
    }

    #[test]
    fn overlapping_matches_highlight_as_one() {
        let b = Buffer::from_bytes(b"xaaaax".to_vec());
        let n = Needle::text("aa", false).unwrap();
        assert_eq!(matches_over(&b, &n, 0..6), vec![1..5]);
        assert_eq!(matches_over(&b, &n, 3..4), vec![2..5]);
    }

    #[test]
    fn hex_bytes_for_pasting() {
        assert_eq!(parse_hex_bytes("de:ad").ok(), None);
        assert_eq!(parse_hex_bytes("0xDE 0xad").unwrap(), [0xde, 0xad]);
        assert_eq!(parse_hex_bytes("").unwrap(), Vec::<u8>::new());
    }
}
