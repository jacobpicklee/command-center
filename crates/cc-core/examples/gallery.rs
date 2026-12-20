//! Draws one of everything to a PNG: `cargo run -p cc-core --example gallery -- out.png`
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Image, Rect, Result, Style, shot};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{IDI_SHIELD, LoadIconW};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let path = std::env::args().nth(1).unwrap_or("gallery.png".into());
    let icon = Image::from_hicon(unsafe { LoadIconW(None, IDI_SHIELD) }?).expect("system icon");
    let icon = Bitmap::new(&icon)?;
    let paint = |c: &Canvas| {
        c.panel();
        let mut r = c.bounds().inset(16.0, 14.0);
        c.text("command center", r.take_top(28.0), Style::new(16.0, TEXT).bold());
        c.text("right aligned", Rect::new(16.0, 14.0, 388.0, 28.0), Style::new(12.0, SUBTEXT0).right());
        let mut row = r.take_top(40.0);
        c.button(1, row);
        c.bitmap(&icon, row.take_left(40.0).center(24.0, 24.0), 1.0);
        c.switch(2, row.take_right(52.0), true);
        c.switch(3, row.take_right(44.0), false);
        c.text_marked("Visual Studio Code", row, Style::new(14.0, TEXT), &[0, 7, 14], ACCENT);
        c.slider(4, r.take_top(30.0).inset(4.0, 0.0), 0.35);
        let line = r.take_top(30.0);
        let glyphs = ['\u{f0c7}', '\u{f028}', '\u{f476}', '\u{f011}', '\u{f002}', '\u{f293}'];
        for (i, g) in glyphs.into_iter().enumerate() {
            c.glyph(
                g,
                Rect::new(line.x + i as f32 * 34.0, line.y, 30.0, 30.0),
                16.0,
                [BLUE, TEAL, MAUVE, RED, TEXT, SKY][i],
            );
        }
        c.text("A title that is much too long for the space it has", r.take_top(24.0), Style::new(13.0, TEXT));
        let long = "Wrapped text that keeps going past two lines, so it has to be cut off with dots at the end of the \
                    second line instead of running into whatever comes below it.";
        let used = c.paragraph(long, r, Style::new(12.0, SUBTEXT0), 2);
        c.fill(Rect::new(r.x, r.y + used + 4.0, r.w, 1.0), 0.0, SURFACE1);
    };
    shot::png(path.as_ref(), 420.0, 240.0, Some(1), shot::DESKTOP, paint)
}
