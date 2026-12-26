//! Where the tiles go: rows of them, each row centred. Logical pixels.

use cc_core::Rect;

/// Around everything.
const PAD: f32 = 12.0;
/// Between tiles.
const GAP: f32 = 4.0;
/// Around a preview, inside its tile.
pub const INSIDE: f32 = 8.0;
/// Icon and title above the preview.
pub const HEAD: f32 = 36.0;
/// What was typed, and the line below it.
pub const FIELD: f32 = 52.0;
const LINE: f32 = 1.0;
/// Room for something to read above a narrow window.
const NARROWEST: f32 = 120.0;
/// Windows wider than this get a flatter preview.
const WIDEST: f32 = 2.6;
/// The panel is at least this wide when it has a field or nothing to show.
const PLAIN: f32 = 556.0;
const NOTHING: f32 = 48.0;
/// The panel is never wider, apart from `PAD`.
const FULL: f32 = 1180.0;
/// Kept free between the panel and the edge of the screen, on both sides together.
const MARGIN: f32 = 56.0;
/// How high the previews are, and in how many rows at most. Fewer windows get bigger ones.
const SIZES: [(f32, usize); 5] = [(200.0, 1), (160.0, 2), (112.0, 3), (88.0, 4), (64.0, usize::MAX)];

/// The room on a screen of this size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    w: f32,
    h: f32,
}

impl Room {
    pub fn on(screen: (f32, f32)) -> Room {
        Room { w: (screen.0 - MARGIN - 2.0 * PAD).min(FULL), h: screen.1 - MARGIN - 2.0 * PAD - FIELD - LINE }
    }

    fn rows(&self, height: f32) -> usize {
        (((self.h + GAP) / (tall(height) + GAP)) as usize).max(1)
    }
}

fn tall(height: f32) -> f32 {
    HEAD + height + INSIDE
}

fn wide(aspect: f32, height: f32) -> f32 {
    (height * aspect.clamp(0.0, WIDEST)).max(NARROWEST) + 2.0 * INSIDE
}

/// How many tiles are in each row.
fn split(aspects: &[f32], height: f32, room: Room) -> Vec<usize> {
    let mut rows: Vec<usize> = Vec::new();
    let mut x = f32::MAX;
    for &aspect in aspects {
        let w = wide(aspect, height);
        match rows.last_mut() {
            Some(row) if x + w <= room.w => *row += 1,
            _ => {
                rows.push(1);
                x = 0.0;
            }
        }
        x += w + GAP;
    }
    rows
}

/// How high the previews of windows with these shapes (width by height) can be.
pub fn preview_height(aspects: &[f32], room: Room) -> f32 {
    let fits = |&&(height, most): &&(f32, usize)| split(aspects, height, room).len() <= most.min(room.rows(height));
    SIZES.iter().find(fits).or(SIZES.last()).map_or(64.0, |s| s.0)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub size: (f32, f32),
    pub field: Rect,
    /// Those in rows that do not fit are above or below the panel, see `visible`.
    tiles: Vec<Rect>,
    /// The row each tile is in.
    row_of: Vec<usize>,
    /// Rows above the first one shown.
    pub first: usize,
    shown: usize,
}

impl Layout {
    /// `first` is the row that was at the top before. The one with `selected` is always there.
    pub fn new(aspects: &[f32], height: f32, field: bool, room: Room, selected: usize, first: usize) -> Layout {
        let rows = split(aspects, height, room);
        let row_of: Vec<usize> = rows.iter().enumerate().flat_map(|(r, &n)| std::iter::repeat_n(r, n)).collect();
        let shown = rows.len().min(room.rows(height));
        let at = row_of.get(selected).copied().unwrap_or(0);
        let first = first.min(at).max((at + 1).saturating_sub(shown)).min(rows.len() - shown);

        let widths: Vec<f32> = aspects.iter().map(|&a| wide(a, height)).collect();
        let mut rest = &widths[..];
        let mut row_widths = Vec::new();
        for &n in &rows {
            let (row, after) = rest.split_at(n.min(rest.len()));
            rest = after;
            row_widths.push(row.iter().sum::<f32>() + GAP * (n as f32 - 1.0));
        }
        let least = if field || rows.is_empty() { PLAIN } else { 0.0 };
        let w = row_widths.iter().copied().fold(least, f32::max) + 2.0 * PAD;
        let top = if field { FIELD + LINE } else { 0.0 };
        let below = if rows.is_empty() { NOTHING } else { shown as f32 * (tall(height) + GAP) - GAP };

        let mut tiles = Vec::with_capacity(widths.len());
        let (mut row, mut x) = (usize::MAX, 0.0);
        for (&tile, &r) in widths.iter().zip(&row_of) {
            if r != row {
                row = r;
                x = (w - row_widths[r]) / 2.0;
            }
            let y = top + PAD + (r as f32 - first as f32) * (tall(height) + GAP);
            tiles.push(Rect::new(x, y, tile, tall(height)));
            x += tile + GAP;
        }
        Layout { size: (w, top + 2.0 * PAD + below), field: Rect::new(0.0, 0.0, w, top), tiles, row_of, first, shown }
    }

    pub fn visible(&self, tile: usize) -> Option<Rect> {
        let row = *self.row_of.get(tile)?;
        (self.first..self.first + self.shown).contains(&row).then(|| self.tiles[tile])
    }

    /// The tile above or below. The nearest, as rows have different lengths.
    pub fn next_row(&self, tile: usize, down: bool) -> Option<usize> {
        let row = *self.row_of.get(tile)?;
        let row = if down { row + 1 } else { row.checked_sub(1)? };
        let middle = |r: &Rect| r.x + r.w / 2.0;
        let from = middle(self.tiles.get(tile)?);
        let there = self.tiles.iter().enumerate().filter(|(i, _)| self.row_of[*i] == row);
        let away = |r: &Rect| (middle(r) - from).abs();
        there.min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b))).map(|(i, _)| i)
    }
}

/// The part of a tile for the preview.
pub fn preview(tile: Rect) -> Rect {
    Rect::new(tile.x + INSIDE, tile.y + HEAD, tile.w - 2.0 * INSIDE, tile.h - HEAD - INSIDE)
}

/// Where a picture of this size goes: in the middle, whole, and never enlarged.
pub fn fit(size: (f32, f32), into: Rect) -> Rect {
    let scale = (into.w / size.0.max(1.0)).min(into.h / size.1.max(1.0)).min(1.0);
    let (w, h) = (size.0 * scale, size.1 * scale);
    Rect::new(into.x + (into.w - w) / 2.0, into.y + (into.h - h) / 2.0, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: (f32, f32) = (1707.0, 960.0);
    const FILM: f32 = 1.78;

    fn all_inside(l: &Layout, count: usize) {
        for i in 0..count {
            let Some(t) = l.visible(i) else { continue };
            assert!(t.x >= PAD - 0.01 && t.right() <= l.size.0 - PAD + 0.01, "{i}: {t:?} in {:?}", l.size);
            assert!(t.y >= l.field.h + PAD && t.bottom() <= l.size.1 - PAD + 0.01, "{i}: {t:?} in {:?}", l.size);
            for j in 0..i {
                let both = l.visible(j).map_or(Rect::default(), |o| o.intersect(&t));
                assert_eq!(both.w * both.h, 0.0, "{i} and {j} overlap");
            }
        }
    }

    #[test]
    fn fewer_windows_are_bigger() {
        let room = Room::on(DESK);
        let height = |n: usize| preview_height(&vec![FILM; n], room);
        assert_eq!([1, 3, 4, 6, 8, 14, 40].map(height), [200.0, 200.0, 160.0, 160.0, 112.0, 112.0, 64.0]);
    }

    #[test]
    fn the_panel_fits_on_every_screen() {
        for screen in [DESK, (1280.0, 720.0), (1080.0, 1920.0), (640.0, 480.0), (3440.0, 1440.0)] {
            let room = Room::on(screen);
            for n in [0, 1, 2, 5, 9, 23, 60, 200] {
                let aspects: Vec<f32> = (0..n).map(|i| [FILM, 0.56, 1.5, 3.6, 1.0][i % 5]).collect();
                let height = preview_height(&aspects, room);
                for field in [false, true] {
                    for selected in [0, n / 2, n.saturating_sub(1)] {
                        let l = Layout::new(&aspects, height, field, room, selected, 0);
                        assert!(l.size.0 <= screen.0 && l.size.1 <= screen.1, "{n} on {screen:?}: {:?}", l.size);
                        assert_eq!(l.visible(selected).is_some(), n > 0);
                        all_inside(&l, n);
                    }
                }
            }
        }
    }

    #[test]
    fn rows_scroll_no_more_than_needed() {
        let (room, aspects) = (Room::on((1280.0, 720.0)), [FILM; 200]);
        let at = |selected, first| Layout::new(&aspects, 64.0, false, room, selected, first).first;
        let shown = Layout::new(&aspects, 64.0, false, room, 0, 0).shown;
        assert_eq!((at(0, 0), at(0, 7)), (0, 0));
        let last = at(199, 0);
        assert!(last > 0 && shown > 1);
        assert_eq!(at(199, last), last);
        assert_eq!(at(190, last), last, "still on the panel, so nothing moves");
        assert_eq!(at(199, 1_000), last, "never past the end");
    }

    #[test]
    fn rows_are_centred() {
        let l = Layout::new(&[1.5, 1.5, 1.5, 1.5, 1.5], 200.0, false, Room::on(DESK), 0, 0);
        assert_eq!(l.row_of, [0, 0, 0, 1, 1]);
        assert_eq!(l.tiles[0].x, PAD);
        assert_eq!(l.tiles[3].x, l.size.0 - l.tiles[4].right());
        assert_eq!((l.next_row(0, true), l.next_row(2, true), l.next_row(3, true)), (Some(3), Some(4), None));
        assert_eq!((l.next_row(3, false), l.next_row(0, false), l.next_row(9, true)), (Some(0), None, None));
    }

    #[test]
    fn previews_keep_their_shape() {
        let into = Rect::new(10.0, 20.0, 200.0, 100.0);
        assert_eq!(fit((400.0, 200.0), into), into);
        assert_eq!(fit((100.0, 200.0), into), Rect::new(85.0, 20.0, 50.0, 100.0));
        assert_eq!(fit((50.0, 20.0), into), Rect::new(85.0, 60.0, 50.0, 20.0), "small windows stay small");
        assert_eq!(fit((0.0, 0.0), into).w, 0.0);
    }
}
