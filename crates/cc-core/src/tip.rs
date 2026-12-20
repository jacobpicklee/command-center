use crate::menu::place;
use crate::theme;
use crate::{Canvas, Ctx, Kind, Monitor, PxRect, Result, Style, Surface, measure};

const STYLE: Style = Style::new(12.0, theme::TEXT);
const WIDEST: f32 = 360.0;

/// A tooltip. It shows until dropped. Wait about half a second of hover before opening one.
pub struct Tip {
    _surface: Surface,
}

impl Tip {
    /// `anchor` is the hovered thing, in physical pixels (`Surface::to_screen`).
    pub fn open(ctx: &Ctx, monitor: &Monitor, anchor: PxRect, text: &str) -> Result<Tip> {
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(4).collect();
        let widest = lines.iter().map(|l| measure(l, &STYLE)).fold(0.0, f32::max).min(WIDEST);
        let (w, h) = (widest + 20.0, lines.len().max(1) as f32 * 18.0 + 10.0);
        // Centred on the anchor; `place` keeps it on the screen.
        let shift = anchor.w / 2 - (w * monitor.scale / 2.0) as i32;
        let rect = place(monitor, PxRect { x: anchor.x + shift, ..anchor }, w, h);
        let mut surface = ctx.surface(Kind::Bar, rect, monitor)?;
        surface.draw(|c| paint(c, &lines));
        Ok(Tip { _surface: surface })
    }
}

fn paint(c: &Canvas, lines: &[&str]) {
    let all = c.bounds();
    c.fill(all, theme::RADIUS_SMALL, theme::CRUST);
    c.outline(all, theme::RADIUS_SMALL, theme::BORDER);
    let mut rest = all.inset(10.0, 5.0);
    for line in lines {
        c.text(line, rest.take_top(18.0), STYLE);
    }
}
