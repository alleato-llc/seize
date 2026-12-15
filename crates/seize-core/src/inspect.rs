//! The data inspector: what the bytes at the cursor read as, as each type a
//! developer is likely to be looking for.

/// Byte order for the multi-byte reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Endian {
    #[default]
    Little,
    Big,
}

impl Endian {
    pub const ALL: [Endian; 2] = [Endian::Little, Endian::Big];

    pub fn name(self) -> &'static str {
        match self {
            Endian::Little => "Little-endian",
            Endian::Big => "Big-endian",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Endian::Little => "LE",
            Endian::Big => "BE",
        }
    }
}

impl std::fmt::Display for Endian {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// How many bytes the inspector reads at most (a GUID).
pub const READS: usize = 16;

/// One reading: its name, and its value, or `None` where there are too few
/// bytes left (or they are not that type: an invalid UTF-8 sequence).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub name: &'static str,
    pub value: Option<String>,
    /// How many bytes the value is read from (0 when there is none).
    pub size: usize,
    /// It reads past the end of the selection: the value is not wholly in
    /// what was selected. Set by [`Editor::inspect`](crate::Editor::inspect).
    pub beyond: bool,
}

/// Every reading of `bytes`, the bytes from the cursor on (up to [`READS`]
/// of them).
pub fn inspect(bytes: &[u8], endian: Endian) -> Vec<Reading> {
    let mut out = Vec::new();
    let mut put = |name, value: Option<String>, size: usize| {
        let size = if value.is_some() { size } else { 0 };
        out.push(Reading {
            name,
            value,
            size,
            beyond: false,
        })
    };
    let leb =
        |r: Option<(String, usize)>| (r.as_ref().map(|(v, _)| v.clone()), r.map_or(0, |(_, n)| n));

    put("Binary", bytes.first().map(|b| format!("{b:08b}")), 1);
    put("u8", int::<1>(bytes, endian, false), 1);
    put("i8", int::<1>(bytes, endian, true), 1);
    put("u16", int::<2>(bytes, endian, false), 2);
    put("i16", int::<2>(bytes, endian, true), 2);
    put("u32", int::<4>(bytes, endian, false), 4);
    put("i32", int::<4>(bytes, endian, true), 4);
    put("u64", int::<8>(bytes, endian, false), 8);
    put("i64", int::<8>(bytes, endian, true), 8);
    put(
        "f32",
        take::<4>(bytes, endian).map(|b| float(f32::from_be_bytes(b) as f64, true)),
        4,
    );
    put(
        "f64",
        take::<8>(bytes, endian).map(|b| float(f64::from_be_bytes(b), false)),
        8,
    );
    let (value, n) = leb(uleb128(bytes).map(|(v, n)| (format!("{v} ({n} B)"), n)));
    put("ULEB128", value, n);
    let (value, n) = leb(sleb128(bytes).map(|(v, n)| (format!("{v} ({n} B)"), n)));
    put("SLEB128", value, n);
    put("UTF-8", utf8(bytes), utf8_len(bytes));
    put(
        "Unix time (u32)",
        take::<4>(bytes, endian).map(|b| timestamp(u32::from_be_bytes(b) as i64)),
        4,
    );
    put(
        "Unix time (i64)",
        take::<8>(bytes, endian).map(|b| timestamp(i64::from_be_bytes(b))),
        8,
    );
    put("GUID", guid(bytes, endian), 16);
    out
}

/// The first `N` bytes, most significant first whatever their order in
/// the file.
fn take<const N: usize>(bytes: &[u8], endian: Endian) -> Option<[u8; N]> {
    let mut b: [u8; N] = bytes.get(..N)?.try_into().ok()?;
    if endian == Endian::Little {
        b.reverse();
    }
    Some(b)
}

fn int<const N: usize>(bytes: &[u8], endian: Endian, signed: bool) -> Option<String> {
    let b = take::<N>(bytes, endian)?;
    let mut wide = [0u8; 8];
    wide[8 - N..].copy_from_slice(&b);
    let unsigned = u64::from_be_bytes(wide);
    if !signed {
        return Some(unsigned.to_string());
    }
    let shift = 64 - 8 * N as u32;
    Some(((unsigned << shift) as i64 >> shift).to_string())
}

/// A float as Rust writes it most briefly, read back as the same number.
fn float(value: f64, single: bool) -> String {
    if single {
        format!("{:?}", value as f32)
    } else {
        format!("{value:?}")
    }
}

/// An unsigned LEB128 and how many bytes it took; `None` if it does not end
/// within the bytes there are or does not fit 64 bits.
pub fn uleb128(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (i, &b) in bytes.iter().enumerate().take(10) {
        let part = (b & 0x7f) as u64;
        if i == 9 && part > 1 {
            return None;
        }
        value |= part << (7 * i);
        if b & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

/// A signed LEB128 and how many bytes it took.
pub fn sleb128(bytes: &[u8]) -> Option<(i64, usize)> {
    let mut value = 0i64;
    for (i, &b) in bytes.iter().enumerate().take(10) {
        let shift = 7 * i as u32;
        value |= ((b & 0x7f) as i64) << shift;
        if b & 0x80 == 0 {
            if shift + 7 < 64 && b & 0x40 != 0 {
                value |= -1i64 << (shift + 7);
            }
            return Some((value, i + 1));
        }
    }
    None
}

/// How long the UTF-8 sequence its first byte starts says it is.
fn utf8_len(bytes: &[u8]) -> usize {
    match bytes.first() {
        Some(0x00..=0x7f) => 1,
        Some(0xc2..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf4) => 4,
        _ => 0,
    }
}

/// The character the UTF-8 sequence at the start of `bytes` encodes.
fn utf8(bytes: &[u8]) -> Option<String> {
    let len = utf8_len(bytes);
    if len == 0 {
        return None;
    }
    let c = std::str::from_utf8(bytes.get(..len)?)
        .ok()?
        .chars()
        .next()?;
    let shown = if c.is_control() {
        String::new()
    } else {
        format!("'{c}' ")
    };
    Some(format!("{shown}U+{:04X}", c as u32))
}

/// Seconds since 1970 as a UTC date and time, for the years 1 to 9999.
pub fn timestamp(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let secs = seconds.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if !(1..=9999).contains(&year) {
        return "out of range".to_string();
    }
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// A GUID: in little-endian, Microsoft's layout (the first three groups
/// reversed); in big-endian, the bytes in order (RFC 4122).
fn guid(bytes: &[u8], endian: Endian) -> Option<String> {
    let b: [u8; 16] = bytes.get(..16)?.try_into().ok()?;
    let mut order = b;
    if endian == Endian::Little {
        order[0..4].reverse();
        order[4..6].reverse();
        order[6..8].reverse();
    }
    let h = |r: std::ops::Range<usize>| {
        order[r]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    Some(format!(
        "{}-{}-{}-{}-{}",
        h(0..4),
        h(4..6),
        h(6..8),
        h(8..10),
        h(10..16)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(readings: &[Reading], name: &str) -> Option<String> {
        readings
            .iter()
            .find(|r| r.name == name)
            .unwrap()
            .value
            .clone()
    }

    #[test]
    fn integers_both_ways() {
        let bytes = [0xfe, 0xff, 0x00, 0x01];
        let le = inspect(&bytes, Endian::Little);
        assert_eq!(value(&le, "u8").unwrap(), "254");
        assert_eq!(value(&le, "i8").unwrap(), "-2");
        assert_eq!(value(&le, "u16").unwrap(), "65534");
        assert_eq!(value(&le, "i16").unwrap(), "-2");
        assert_eq!(value(&le, "u32").unwrap(), "16842750");
        assert_eq!(value(&le, "u64"), None);
        let be = inspect(&bytes, Endian::Big);
        assert_eq!(value(&be, "u16").unwrap(), "65279");
        assert_eq!(value(&be, "i32").unwrap(), "-16842751");
    }

    #[test]
    fn floats() {
        let le = inspect(&1.5f32.to_le_bytes(), Endian::Little);
        assert_eq!(value(&le, "f32").unwrap(), "1.5");
        let be = inspect(&(-0.1f64).to_be_bytes(), Endian::Big);
        assert_eq!(value(&be, "f64").unwrap(), "-0.1");
    }

    #[test]
    fn leb128() {
        assert_eq!(uleb128(&[0xe5, 0x8e, 0x26]), Some((624_485, 3)));
        assert_eq!(sleb128(&[0xc0, 0xbb, 0x78]), Some((-123_456, 3)));
        assert_eq!(sleb128(&[0x7f]), Some((-1, 1)));
        assert_eq!(uleb128(&[0x80, 0x80]), None);
    }

    #[test]
    fn text_and_time() {
        let r = inspect("é!".as_bytes(), Endian::Little);
        assert_eq!(value(&r, "UTF-8").unwrap(), "'é' U+00E9");
        assert_eq!(
            value(&inspect(&[0x0a], Endian::Little), "UTF-8").unwrap(),
            "U+000A"
        );
        assert_eq!(value(&inspect(&[0xff], Endian::Little), "UTF-8"), None);
        assert_eq!(timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(timestamp(1_700_000_000), "2023-11-14 22:13:20 UTC");
        assert_eq!(timestamp(-86_400), "1969-12-31 00:00:00 UTC");
        assert_eq!(timestamp(i64::MAX), "out of range");
    }

    #[test]
    fn guids() {
        let b: Vec<u8> = (0..16).collect();
        assert_eq!(
            guid(&b, Endian::Little).unwrap(),
            "03020100-0504-0706-0809-0a0b0c0d0e0f"
        );
        assert_eq!(
            guid(&b, Endian::Big).unwrap(),
            "00010203-0405-0607-0809-0a0b0c0d0e0f"
        );
    }
}
