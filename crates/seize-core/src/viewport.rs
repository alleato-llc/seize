//! Which rows are on screen: the first row shown and how many fit, kept so
//! the cursor is visible and no blank rows show past the end. Shared by the
//! window and the terminal, which differ only in how many rows fit.

use crate::dump;

/// The rows on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    /// The first row shown.
    pub top: u64,
    /// How many rows fit (at least one).
    pub fits: usize,
}

impl Default for Viewport {
    fn default() -> Viewport {
        Viewport { top: 0, fits: 32 }
    }
}

impl Viewport {
    /// How many rows fit now. Keeps the view within the file.
    pub fn resize(&mut self, fits: usize, len: u64, width: usize) {
        self.fits = fits.max(1);
        self.clamp(len, width);
    }

    /// Keep the view from running past the last row.
    pub fn clamp(&mut self, len: u64, width: usize) {
        let last = dump::rows(len, width).saturating_sub(self.fits as u64);
        self.top = self.top.min(last);
    }

    /// Scroll so the row holding `cursor` is on screen.
    pub fn reveal(&mut self, cursor: u64, len: u64, width: usize) {
        let row = cursor / width as u64;
        let fits = self.fits as u64;
        if row < self.top {
            self.top = row;
        } else if row >= self.top + fits {
            self.top = row + 1 - fits;
        }
        self.clamp(len, width);
    }

    /// Scroll by `rows` (back if negative), stopping at either end.
    pub fn scroll(&mut self, rows: i64, len: u64, width: usize) {
        self.top = if rows < 0 {
            self.top.saturating_sub(rows.unsigned_abs())
        } else {
            self.top.saturating_add(rows as u64)
        };
        self.clamp(len, width);
    }

    /// Show from row `top` (as far as the end allows).
    pub fn scroll_to(&mut self, top: u64, len: u64, width: usize) {
        self.top = top;
        self.clamp(len, width);
    }

    /// The byte range the rows on screen show (the last row may be partly
    /// past the end).
    pub fn range(&self, width: usize) -> std::ops::Range<u64> {
        let w = width as u64;
        self.top * w..(self.top + self.fits as u64) * w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revealing_scrolls_only_as_far_as_needed() {
        let mut v = Viewport { top: 0, fits: 10 };
        v.reveal(16 * 5, 1600, 16);
        assert_eq!(v.top, 0);
        v.reveal(16 * 10, 1600, 16);
        assert_eq!(v.top, 1);
        v.reveal(0, 1600, 16);
        assert_eq!(v.top, 0);
        // The end: the row past the last byte is the last shown.
        v.reveal(1600, 1600, 16);
        assert_eq!(v.top, 101 - 10);
    }

    #[test]
    fn scrolling_stops_at_both_ends_and_small_files_never_scroll() {
        let mut v = Viewport { top: 0, fits: 10 };
        v.scroll(-5, 1600, 16);
        assert_eq!(v.top, 0);
        v.scroll(i64::MAX, 1600, 16);
        assert_eq!(v.top, 91);
        v.scroll(i64::MIN, 1600, 16);
        assert_eq!(v.top, 0);
        v.scroll(5, 16, 16);
        assert_eq!(v.top, 0, "two rows fit in ten");
        v.resize(0, 1600, 16);
        assert_eq!(v.fits, 1);
        v.scroll_to(u64::MAX, 1600, 16);
        assert_eq!(v.top, 100);
        assert_eq!(v.range(16), 1600..1616);
    }
}
