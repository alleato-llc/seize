//! The landing page's pictures of the window. `SEIZE_SITE=<web dir>` writes
//! them (`scripts/site-shots.sh` does); without it nothing runs.
//!
//! What is open is made here: seize's own icon as a PNG, and a made-up log.
//! No one's picture and no one's path ends up on the page.

mod common;

use std::path::{Path, PathBuf};

use common::Session;
use rime::testing::Harness;
use seize_core::inspect::Endian;
use seize_gui::app::Side;
use seize_gui::grid::GridEvent;
use seize_gui::{icon, Key, Message, Press};

/// Rows the grid has room for at the harness's window size.
const ROWS: usize = 31;

fn site() -> Option<PathBuf> {
    std::env::var_os("SEIZE_SITE").map(PathBuf::from)
}

fn shoot(s: &mut Session, web: &Path, name: &str) {
    for (dark, look) in [(false, "light"), (true, "dark")] {
        s.send(Message::SystemAppearance(dark));
        let theme = s.app.palette().surface_theme("seize");
        let image = rime::testing::render(s.view(), &theme, s.size());
        let path = web.join(format!("public/screenshots/{name}-{look}.png"));
        rime::testing::write_png(&path, &image);
    }
}

#[test]
fn site_fields() {
    let Some(web) = site() else { return };
    let png = icon::png(180).unwrap();
    std::fs::write(web.join("public/apple-touch-icon.png"), &png).unwrap();
    let mut s = Session::with_fields("seize.png", &png);
    s.send(Message::Grid(GridEvent::Fits(ROWS)));
    s.send(Message::Side(Side::Fields));
    s.send(Message::GotoInput("0x10".into()));
    s.send(Message::GotoSubmit);
    shoot(&mut s, &web, "fields");
}

/// A log of a made-up weather station: 48-byte records, little-endian.
fn log() -> Vec<u8> {
    let places = ["Harbour", "Lighthouse", "North pier", "Boathouse"];
    let mut out = Vec::new();
    for i in 0..24u32 {
        out.extend_from_slice(b"REC");
        out.push(1 + (i % 3) as u8);
        out.extend_from_slice(&i.to_le_bytes());
        out.extend_from_slice(&(1_790_000_000 + i * 900).to_le_bytes());
        out.extend_from_slice(&(11.5 + (i % 7) as f32 * 0.25).to_le_bytes());
        let mut place = [0u8; 16];
        let name = places[i as usize % places.len()].as_bytes();
        place[..name.len()].copy_from_slice(name);
        out.extend_from_slice(&place);
        out.extend_from_slice(&(101_325 + u64::from(i) * 7).to_le_bytes());
        let check = (i + 1).wrapping_mul(0x9e37_79b9);
        out.extend_from_slice(&check.to_be_bytes());
        out.extend_from_slice(&check.rotate_left(13).to_be_bytes());
    }
    out
}

#[test]
fn site_inspector() {
    let Some(web) = site() else { return };
    let mut s = Session::with_fields("station.log", &log());
    s.send(Message::Grid(GridEvent::Fits(ROWS)));
    s.send(Message::Endian(Endian::Little));
    s.send(Message::FindInput("52 45 43 ??".into()));
    // An edit (the second record's temperature), then its time selected.
    s.send(Message::GotoInput("0x30 + 12".into()));
    s.send(Message::GotoSubmit);
    s.type_text("00005041");
    s.send(Message::GotoInput("0x30 + 8".into()));
    s.send(Message::GotoSubmit);
    for _ in 0..3 {
        s.key(Press::key(Key::Right).shifted());
    }
    shoot(&mut s, &web, "inspector");
}
