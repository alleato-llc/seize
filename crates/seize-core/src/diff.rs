//! Where two files differ, byte for byte at the same offsets: what
//! `seize diff` prints. Bytes are compared in place, not aligned, which is
//! what a patched binary or a changed header needs.

use std::ops::Range;

use crate::buffer::Buffer;

const WINDOW: u64 = 1 << 20;

/// Where two buffers differ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diff {
    /// The runs of offsets where the bytes differ, or where only one of the
    /// two has bytes.
    pub runs: Vec<Range<u64>>,
    /// Whether there were more runs than were asked for.
    pub more: bool,
    /// How many bytes differ in the runs found.
    pub bytes: u64,
}

impl Diff {
    pub fn same(&self) -> bool {
        self.runs.is_empty()
    }
}

/// The first `limit` runs where `a` and `b` differ.
pub fn diff(a: &Buffer, b: &Buffer, limit: usize) -> Diff {
    let common = a.len().min(b.len());
    let longest = a.len().max(b.len());
    let mut runs: Vec<Range<u64>> = Vec::new();
    let mut more = false;
    // Join a run on to the last, or start one if there is room.
    let add = |at: u64, end: u64, runs: &mut Vec<Range<u64>>| -> bool {
        if let Some(last) = runs.last_mut() {
            if last.end == at {
                last.end = end;
                return true;
            }
        }
        if runs.len() == limit {
            return false;
        }
        runs.push(at..end);
        true
    };
    let mut start = 0;
    'windows: while start < common {
        let end = (start + WINDOW).min(common);
        let (x, y) = (a.slice(start..end), b.slice(start..end));
        if x != y {
            for (i, (p, q)) in x.iter().zip(&y).enumerate() {
                if p != q {
                    let at = start + i as u64;
                    if !add(at, at + 1, &mut runs) {
                        more = true;
                        break 'windows;
                    }
                }
            }
        }
        start = end;
    }
    if !more && longest > common && !add(common, longest, &mut runs) {
        more = true;
    }
    let bytes = runs.iter().map(|r| r.end - r.start).sum();
    Diff { runs, more, bytes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_join_and_the_tail_counts() {
        let a = Buffer::from_bytes(b"abcdefgh".to_vec());
        let b = Buffer::from_bytes(b"aXYdefgZ!!".to_vec());
        let d = diff(&a, &b, 10);
        assert_eq!(d.runs, [1..3, 7..10]);
        assert_eq!(d.bytes, 5);
        assert!(!d.more);
        let first = diff(&a, &b, 1);
        assert_eq!(first.runs, vec![1..3]);
        assert!(first.more);
        assert!(diff(&a, &a, 10).same());
    }
}
