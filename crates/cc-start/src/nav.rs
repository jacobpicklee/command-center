//! How the arrow keys move between the pinned grid, the list and the power buttons.

use crate::layout::COLUMNS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    Sleep,
    Restart,
    ShutDown,
}

impl Power {
    /// Left to right, as they sit in the footer.
    pub const ALL: [Power; 4] = [Power::Lock, Power::Sleep, Power::Restart, Power::ShutDown];

    /// What the button turns into before it does anything.
    pub fn question(self) -> Option<&'static str> {
        match self {
            Power::Restart => Some("Restart?"),
            Power::ShutDown => Some("Shut down?"),
            Power::Lock | Power::Sleep => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Pinned(usize),
    /// Position in the list, or in the search results.
    Row(usize),
    Button(Power),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Tab and Shift+Tab: to the next part of the panel.
    Next,
    Previous,
}

/// What there is to move over.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shape {
    pub pins: usize,
    pub rows: usize,
    /// First and one past the last row that are wholly in view.
    pub seen: (usize, usize),
}

/// Where `step` leads. `column` remembers where the grid was left, to come back to it.
pub fn step(focus: Option<Focus>, step: Step, shape: Shape, column: &mut usize) -> Option<Focus> {
    use Focus::*;
    let Shape { pins, rows, seen } = shape;
    // A focus on something that is gone counts as none.
    let focus = focus.filter(|f| match *f {
        Pinned(i) => i < pins,
        Row(i) => i < rows,
        Button(_) => true,
    });
    if let Some(Pinned(i)) = focus {
        *column = i % COLUMNS;
    }
    let last_pin_row = pins.saturating_sub(1) / COLUMNS;
    let up_into_grid = (pins > 0).then(|| Pinned((last_pin_row * COLUMNS + *column).min(pins - 1)));
    let row = |i: usize| (rows > 0).then(|| Row(i.min(rows - 1)));
    let top = row(seen.0);
    let first = (pins > 0).then_some(Pinned(0)).or(top);
    let button = Some(Button(Power::Lock));
    let page = seen.1.saturating_sub(seen.0).saturating_sub(1).max(1);

    if matches!(step, Step::Next | Step::Previous) {
        let parts = [(pins > 0).then_some(Pinned(0)), top, button];
        let here = match focus {
            Some(Pinned(_)) => 0,
            Some(Row(_)) => 1,
            Some(Button(_)) => 2,
            None if step == Step::Next => 2,
            None => 0,
        };
        let towards = if step == Step::Next { 1 } else { 2 };
        return (1..=3).find_map(|n| parts[(here + n * towards) % 3]).or(focus);
    }

    let next = match focus {
        None => match step {
            Step::Down | Step::Right | Step::Home | Step::PageDown => first,
            Step::Up => button,
            _ => None,
        },
        Some(Pinned(i)) => match step {
            Step::Left => Some(Pinned(i.saturating_sub(1))),
            Step::Right => Some(Pinned((i + 1).min(pins.saturating_sub(1)))),
            Step::Up if i >= COLUMNS => Some(Pinned(i - COLUMNS)),
            Step::Down if i + COLUMNS < pins => Some(Pinned(i + COLUMNS)),
            // A shorter last row is still below.
            Step::Down if i / COLUMNS < last_pin_row => Some(Pinned(pins - 1)),
            Step::Down => top.or(button),
            Step::Home => Some(Pinned(0)),
            Step::End => Some(Pinned(pins.saturating_sub(1))),
            Step::PageDown => top,
            _ => None,
        },
        Some(Row(i)) => match step {
            Step::Up if i > 0 => row(i - 1),
            Step::Up => up_into_grid,
            Step::Down if i + 1 < rows => row(i + 1),
            Step::Down => button,
            Step::PageUp => row(i.saturating_sub(page)),
            Step::PageDown => row(i + page),
            Step::Home => row(0),
            Step::End => row(rows.saturating_sub(1)),
            _ => None,
        },
        Some(Button(p)) => {
            let at = Power::ALL.iter().position(|&q| q == p).unwrap_or(0);
            match step {
                Step::Left => Some(Button(Power::ALL[at.saturating_sub(1)])),
                Step::Right => Some(Button(Power::ALL[(at + 1).min(3)])),
                Step::Home => Some(Button(Power::ALL[0])),
                Step::End => Some(Button(Power::ALL[3])),
                Step::Up => row(seen.1.saturating_sub(1)).or(up_into_grid),
                _ => None,
            }
        }
    };
    next.or(focus)
}

#[cfg(test)]
mod tests {
    use super::Focus::*;
    use super::Step::*;
    use super::*;

    const LOCK: Focus = Button(Power::Lock);

    /// Eight pins (a full row and two), twenty apps, rows 0 to 4 in view.
    fn shape() -> Shape {
        Shape { pins: 8, rows: 20, seen: (0, 5) }
    }

    fn walk(from: Option<Focus>, steps: &[Step]) -> Option<Focus> {
        let mut column = 0;
        steps.iter().fold(from, |f, &s| step(f, s, shape(), &mut column))
    }

    #[test]
    fn down_goes_through_grid_list_and_footer() {
        assert_eq!(walk(None, &[Down]), Some(Pinned(0)));
        assert_eq!(walk(None, &[Down, Down]), Some(Pinned(6)));
        assert_eq!(walk(None, &[Down, Down, Down]), Some(Row(0)));
        assert_eq!(walk(Some(Row(19)), &[Down]), Some(LOCK));
        assert_eq!(walk(Some(LOCK), &[Down]), Some(LOCK));
        assert_eq!(walk(Some(LOCK), &[Up]), Some(Row(4)));
        assert_eq!(walk(Some(Pinned(0)), &[Up]), Some(Pinned(0)));
    }

    #[test]
    fn the_column_is_remembered_and_short_rows_are_reachable() {
        assert_eq!(walk(Some(Pinned(4)), &[Down]), Some(Pinned(7)));
        assert_eq!(walk(Some(Pinned(1)), &[Down, Down, Up]), Some(Pinned(7)));
        assert_eq!(walk(Some(Pinned(1)), &[Down, Down, Up, Up]), Some(Pinned(1)));
        assert_eq!(walk(Some(Pinned(5)), &[Right, Right, Right]), Some(Pinned(7)));
        assert_eq!(walk(Some(Pinned(0)), &[Left]), Some(Pinned(0)));
    }

    #[test]
    fn pages_and_ends_of_the_list() {
        assert_eq!(walk(Some(Row(0)), &[PageDown]), Some(Row(4)));
        assert_eq!(walk(Some(Row(18)), &[PageDown]), Some(Row(19)));
        assert_eq!(walk(Some(Row(10)), &[PageUp]), Some(Row(6)));
        assert_eq!(walk(Some(Row(10)), &[End]), Some(Row(19)));
        assert_eq!(walk(Some(Row(10)), &[Home]), Some(Row(0)));
        assert_eq!(walk(Some(Row(10)), &[Left, Right]), Some(Row(10)));
    }

    #[test]
    fn tab_goes_round_the_parts() {
        assert_eq!(walk(None, &[Next]), Some(Pinned(0)));
        assert_eq!(walk(None, &[Next, Next]), Some(Row(0)));
        assert_eq!(walk(None, &[Next, Next, Next]), Some(LOCK));
        assert_eq!(walk(None, &[Next, Next, Next, Next]), Some(Pinned(0)));
        assert_eq!(walk(None, &[Previous]), Some(LOCK));
        assert_eq!(walk(Some(Pinned(3)), &[Previous]), Some(LOCK));
    }

    #[test]
    fn footer_buttons() {
        assert_eq!(walk(Some(LOCK), &[Right, Right]), Some(Button(Power::Restart)));
        assert_eq!(walk(Some(LOCK), &[Left]), Some(LOCK));
        assert_eq!(walk(Some(LOCK), &[End, Right]), Some(Button(Power::ShutDown)));
    }

    #[test]
    fn nothing_to_show_is_safe() {
        let empty = Shape::default();
        for focus in [None, Some(Pinned(3)), Some(Row(3)), Some(LOCK)] {
            for s in [Up, Down, Left, Right, Home, End, PageUp, PageDown, Next, Previous] {
                let after = step(focus, s, empty, &mut 5);
                assert!(
                    !matches!(after, Some(Pinned(i) | Row(i)) if Some(Pinned(i)) != focus && Some(Row(i)) != focus)
                );
            }
        }
        // A search: rows only, and Up from the first stays.
        let found = Shape { pins: 0, rows: 3, seen: (0, 3) };
        assert_eq!(step(Some(Row(0)), Up, found, &mut 0), Some(Row(0)));
        assert_eq!(step(Some(LOCK), Up, found, &mut 0), Some(Row(2)));
    }
}
