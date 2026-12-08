// grid/tests.rs was originally taken from Alacritty
// https://github.com/alacritty/alacritty/blob/e35e5ad14fce8456afdd89f2b392b9924bb27471/alacritty_terminal/src/grid/tests.rs
// which is licensed under Apache 2.0 license.

use super::*;

use crate::crosswords::square::Square;

impl GridSquare for usize {
    fn is_empty(&self) -> bool {
        *self == 0
    }

    fn reset(&mut self, template: &Self) {
        *self = *template;
    }
}

// Scroll up moves lines upward.
#[test]
fn scroll_up() {
    let mut grid = Grid::<usize>::new(10, 1, 0);
    for i in 0..10 {
        grid[Line(i as i32)][Column(0)] = i;
    }

    grid.scroll_up(&(Line(0)..Line(10)), 2);

    assert_eq!(grid[Line(0)][Column(0)], 2);
    assert_eq!(grid[Line(0)].occ, 1);
    assert_eq!(grid[Line(1)][Column(0)], 3);
    assert_eq!(grid[Line(1)].occ, 1);
    assert_eq!(grid[Line(2)][Column(0)], 4);
    assert_eq!(grid[Line(2)].occ, 1);
    assert_eq!(grid[Line(3)][Column(0)], 5);
    assert_eq!(grid[Line(3)].occ, 1);
    assert_eq!(grid[Line(4)][Column(0)], 6);
    assert_eq!(grid[Line(4)].occ, 1);
    assert_eq!(grid[Line(5)][Column(0)], 7);
    assert_eq!(grid[Line(5)].occ, 1);
    assert_eq!(grid[Line(6)][Column(0)], 8);
    assert_eq!(grid[Line(6)].occ, 1);
    assert_eq!(grid[Line(7)][Column(0)], 9);
    assert_eq!(grid[Line(7)].occ, 1);
    assert_eq!(grid[Line(8)][Column(0)], 0); // was 0.
    assert_eq!(grid[Line(8)].occ, 0);
    assert_eq!(grid[Line(9)][Column(0)], 0); // was 1.
    assert_eq!(grid[Line(9)].occ, 0);
}

// Scroll down moves lines downward.
#[test]
fn scroll_down() {
    let mut grid = Grid::<usize>::new(10, 1, 0);
    for i in 0..10 {
        grid[Line(i as i32)][Column(0)] = i;
    }

    grid.scroll_down(&(Line(0)..Line(10)), 2);

    assert_eq!(grid[Line(0)][Column(0)], 0); // was 8.
    assert_eq!(grid[Line(0)].occ, 0);
    assert_eq!(grid[Line(1)][Column(0)], 0); // was 9.
    assert_eq!(grid[Line(1)].occ, 0);
    assert_eq!(grid[Line(2)][Column(0)], 0);
    assert_eq!(grid[Line(2)].occ, 1);
    assert_eq!(grid[Line(3)][Column(0)], 1);
    assert_eq!(grid[Line(3)].occ, 1);
    assert_eq!(grid[Line(4)][Column(0)], 2);
    assert_eq!(grid[Line(4)].occ, 1);
    assert_eq!(grid[Line(5)][Column(0)], 3);
    assert_eq!(grid[Line(5)].occ, 1);
    assert_eq!(grid[Line(6)][Column(0)], 4);
    assert_eq!(grid[Line(6)].occ, 1);
    assert_eq!(grid[Line(7)][Column(0)], 5);
    assert_eq!(grid[Line(7)].occ, 1);
    assert_eq!(grid[Line(8)][Column(0)], 6);
    assert_eq!(grid[Line(8)].occ, 1);
    assert_eq!(grid[Line(9)][Column(0)], 7);
    assert_eq!(grid[Line(9)].occ, 1);
}

#[test]
fn scroll_down_with_history() {
    let mut grid = Grid::<usize>::new(10, 1, 1);
    grid.increase_scroll_limit(1);
    for i in 0..10 {
        grid[Line(i as i32)][Column(0)] = i;
    }

    grid.scroll_down(&(Line(0)..Line(10)), 2);

    assert_eq!(grid[Line(0)][Column(0)], 0); // was 8.
    assert_eq!(grid[Line(0)].occ, 0);
    assert_eq!(grid[Line(1)][Column(0)], 0); // was 9.
    assert_eq!(grid[Line(1)].occ, 0);
    assert_eq!(grid[Line(2)][Column(0)], 0);
    assert_eq!(grid[Line(2)].occ, 1);
    assert_eq!(grid[Line(3)][Column(0)], 1);
    assert_eq!(grid[Line(3)].occ, 1);
    assert_eq!(grid[Line(4)][Column(0)], 2);
    assert_eq!(grid[Line(4)].occ, 1);
    assert_eq!(grid[Line(5)][Column(0)], 3);
    assert_eq!(grid[Line(5)].occ, 1);
    assert_eq!(grid[Line(6)][Column(0)], 4);
    assert_eq!(grid[Line(6)].occ, 1);
    assert_eq!(grid[Line(7)][Column(0)], 5);
    assert_eq!(grid[Line(7)].occ, 1);
    assert_eq!(grid[Line(8)][Column(0)], 6);
    assert_eq!(grid[Line(8)].occ, 1);
    assert_eq!(grid[Line(9)][Column(0)], 7);
    assert_eq!(grid[Line(9)].occ, 1);
}

// Test that GridIterator works.
#[test]
fn test_iter() {
    let assert_indexed = |value: usize, indexed: Option<Indexed<&usize>>| {
        assert_eq!(Some(&value), indexed.map(|indexed| indexed.square));
    };

    let mut grid = Grid::<usize>::new(5, 5, 0);
    for i in 0..5 {
        for j in 0..5 {
            grid[Line(i)][Column(j)] = i as usize * 5 + j;
        }
    }

    let mut iter = grid.iter_from(Pos::new(Line(0), Column(0)));

    assert_eq!(None, iter.prev());
    assert_indexed(1, iter.next());
    assert_eq!(Column(1), iter.pos().col);
    assert_eq!(0, iter.pos().row);

    assert_indexed(2, iter.next());
    assert_indexed(3, iter.next());
    assert_indexed(4, iter.next());

    // Test line-wrapping.
    assert_indexed(5, iter.next());
    assert_eq!(Column(0), iter.pos().col);
    assert_eq!(1, iter.pos().row);

    assert_indexed(4, iter.prev());
    assert_eq!(Column(4), iter.pos().col);
    assert_eq!(0, iter.pos().row);

    // Make sure iter.cell() returns the current iterator position.
    assert_eq!(&4, iter.square());

    // Test that iter ends at end of grid.
    let mut final_iter = grid.iter_from(Pos {
        row: Line(4),
        col: Column(4),
    });
    assert_eq!(None, final_iter.next());
    assert_indexed(23, final_iter.prev());
}

#[test]
fn shrink_reflow() {
    let mut grid = Grid::<Square>::new(1, 5, 2);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = cell('2');
    grid[Line(0)][Column(2)] = cell('3');
    grid[Line(0)][Column(3)] = cell('4');
    grid[Line(0)][Column(4)] = cell('5');

    grid.resize(true, 1, 2);

    assert_eq!(grid.total_lines(), 3);

    assert_eq!(grid[Line(-2)].len(), 2);
    assert_eq!(grid[Line(-2)][Column(0)], cell('1'));
    assert_eq!(grid[Line(-2)][Column(1)], wrap_cell('2'));

    assert_eq!(grid[Line(-1)].len(), 2);
    assert_eq!(grid[Line(-1)][Column(0)], cell('3'));
    assert_eq!(grid[Line(-1)][Column(1)], wrap_cell('4'));

    assert_eq!(grid[Line(0)].len(), 2);
    assert_eq!(grid[Line(0)][Column(0)], cell('5'));
    assert_eq!(grid[Line(0)][Column(1)], Square::default());
}

#[test]
fn shrink_reflow_twice() {
    let mut grid = Grid::<Square>::new(1, 5, 2);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = cell('2');
    grid[Line(0)][Column(2)] = cell('3');
    grid[Line(0)][Column(3)] = cell('4');
    grid[Line(0)][Column(4)] = cell('5');

    grid.resize(true, 1, 4);
    grid.resize(true, 1, 2);

    assert_eq!(grid.total_lines(), 3);

    assert_eq!(grid[Line(-2)].len(), 2);
    assert_eq!(grid[Line(-2)][Column(0)], cell('1'));
    assert_eq!(grid[Line(-2)][Column(1)], wrap_cell('2'));

    assert_eq!(grid[Line(-1)].len(), 2);
    assert_eq!(grid[Line(-1)][Column(0)], cell('3'));
    assert_eq!(grid[Line(-1)][Column(1)], wrap_cell('4'));

    assert_eq!(grid[Line(0)].len(), 2);
    assert_eq!(grid[Line(0)][Column(0)], cell('5'));
    assert_eq!(grid[Line(0)][Column(1)], Square::default());
}

#[test]
fn shrink_reflow_empty_cell_inside_line() {
    let mut grid = Grid::<Square>::new(1, 5, 3);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = Square::default();
    grid[Line(0)][Column(2)] = cell('3');
    grid[Line(0)][Column(3)] = cell('4');
    grid[Line(0)][Column(4)] = Square::default();

    grid.resize(true, 1, 2);

    assert_eq!(grid.total_lines(), 2);

    assert_eq!(grid[Line(-1)].len(), 2);
    assert_eq!(grid[Line(-1)][Column(0)], cell('1'));
    assert_eq!(grid[Line(-1)][Column(1)], wrap_cell('\0'));

    assert_eq!(grid[Line(0)].len(), 2);
    assert_eq!(grid[Line(0)][Column(0)], cell('3'));
    assert_eq!(grid[Line(0)][Column(1)], cell('4'));

    grid.resize(true, 1, 1);

    assert_eq!(grid.total_lines(), 4);

    assert_eq!(grid[Line(-3)].len(), 1);
    assert_eq!(grid[Line(-3)][Column(0)], wrap_cell('1'));

    assert_eq!(grid[Line(-2)].len(), 1);
    assert_eq!(grid[Line(-2)][Column(0)], wrap_cell('\0'));

    assert_eq!(grid[Line(-1)].len(), 1);
    assert_eq!(grid[Line(-1)][Column(0)], wrap_cell('3'));

    assert_eq!(grid[Line(0)].len(), 1);
    assert_eq!(grid[Line(0)][Column(0)], cell('4'));
}

#[test]
fn grow_reflow() {
    let mut grid = Grid::<Square>::new(2, 2, 0);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = wrap_cell('2');
    grid[Line(1)][Column(0)] = cell('3');
    grid[Line(1)][Column(1)] = Square::default();

    grid.resize(true, 2, 3);

    assert_eq!(grid.total_lines(), 2);

    assert_eq!(grid[Line(0)].len(), 3);
    assert_eq!(grid[Line(0)][Column(0)], cell('1'));
    assert_eq!(grid[Line(0)][Column(1)], cell('2'));
    assert_eq!(grid[Line(0)][Column(2)], cell('3'));

    // Make sure rest of grid is empty.
    assert_eq!(grid[Line(1)].len(), 3);
    assert_eq!(grid[Line(1)][Column(0)], Square::default());
    assert_eq!(grid[Line(1)][Column(1)], Square::default());
    assert_eq!(grid[Line(1)][Column(2)], Square::default());
}

#[test]
fn grow_reflow_multiline() {
    let mut grid = Grid::<Square>::new(3, 2, 0);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = wrap_cell('2');
    grid[Line(1)][Column(0)] = cell('3');
    grid[Line(1)][Column(1)] = wrap_cell('4');
    grid[Line(2)][Column(0)] = cell('5');
    grid[Line(2)][Column(1)] = cell('6');

    grid.resize(true, 3, 6);

    assert_eq!(grid.total_lines(), 3);

    assert_eq!(grid[Line(0)].len(), 6);
    assert_eq!(grid[Line(0)][Column(0)], cell('1'));
    assert_eq!(grid[Line(0)][Column(1)], cell('2'));
    assert_eq!(grid[Line(0)][Column(2)], cell('3'));
    assert_eq!(grid[Line(0)][Column(3)], cell('4'));
    assert_eq!(grid[Line(0)][Column(4)], cell('5'));
    assert_eq!(grid[Line(0)][Column(5)], cell('6'));

    // Make sure rest of grid is empty.
    for r in (1..3).map(Line::from) {
        assert_eq!(grid[r].len(), 6);
        for c in 0..6 {
            assert_eq!(grid[r][Column(c)], Square::default());
        }
    }
}

#[test]
fn grow_reflow_disabled() {
    let mut grid = Grid::<Square>::new(2, 2, 0);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = wrap_cell('2');
    grid[Line(1)][Column(0)] = cell('3');
    grid[Line(1)][Column(1)] = Square::default();

    grid.resize(false, 2, 3);

    assert_eq!(grid.total_lines(), 2);

    assert_eq!(grid[Line(0)].len(), 3);
    assert_eq!(grid[Line(0)][Column(0)], cell('1'));
    assert_eq!(grid[Line(0)][Column(1)], wrap_cell('2'));
    assert_eq!(grid[Line(0)][Column(2)], Square::default());

    assert_eq!(grid[Line(1)].len(), 3);
    assert_eq!(grid[Line(1)][Column(0)], cell('3'));
    assert_eq!(grid[Line(1)][Column(1)], Square::default());
    assert_eq!(grid[Line(1)][Column(2)], Square::default());
}

#[test]
fn shrink_reflow_disabled() {
    let mut grid = Grid::<Square>::new(1, 5, 2);
    grid[Line(0)][Column(0)] = cell('1');
    grid[Line(0)][Column(1)] = cell('2');
    grid[Line(0)][Column(2)] = cell('3');
    grid[Line(0)][Column(3)] = cell('4');
    grid[Line(0)][Column(4)] = cell('5');

    grid.resize(false, 1, 2);

    assert_eq!(grid.total_lines(), 1);

    assert_eq!(grid[Line(0)].len(), 2);
    assert_eq!(grid[Line(0)][Column(0)], cell('1'));
    assert_eq!(grid[Line(0)][Column(1)], cell('2'));
}

// https://github.com/rust-lang/rust-clippy/pull/6375
#[allow(clippy::all)]
fn cell(c: char) -> Square {
    let mut cell = Square::default();
    cell.set_c(c);
    cell
}

fn wrap_cell(c: char) -> Square {
    let mut cell = cell(c);
    cell.set_wrapline(true);
    cell
}

fn wide_cell(c: char) -> Square {
    let mut cell = cell(c);
    cell.set_wide(crate::crosswords::square::Wide::Wide);
    cell
}

fn spacer_cell() -> Square {
    let mut cell = Square::default();
    cell.set_wide(crate::crosswords::square::Wide::Spacer);
    cell
}

#[test]
fn shrink_reflow_remap_tracks_displaced_wide_char() {
    // A wrapped tail of exactly `columns - 1` cells is buffered into
    // the next row, whose first cell is a wide char. The spacer logic
    // displaces that wide char into the following push, so the remap
    // must record the row after the one receiving the buffered tail.
    let mut grid = Grid::<Square>::new(3, 8, 4);
    for (n, c) in "1234567".chars().enumerate() {
        grid[Line(0)][Column(n)] = cell(c);
    }
    grid[Line(0)][Column(6)] = wrap_cell('7');
    grid[Line(1)][Column(0)] = wide_cell('W');
    grid[Line(1)][Column(1)] = spacer_cell();
    grid[Line(1)][Column(2)] = cell('x');

    grid.track_reflow_remap = true;
    grid.resize(true, 3, 4);
    grid.track_reflow_remap = false;

    let remap = grid.reflow_remap.take().expect("remap must be recorded");
    assert_eq!(remap.base_abs, 0);
    // Old row 0 lands at 0; the wide-char row's first cell lands at 2
    // (position 1 holds the buffered "567" tail plus the spacer); the
    // trailing blank row paid for the row the wrap added and is gone.
    assert_eq!(remap.new_pos, vec![0, 2, -1]);
    assert_eq!(
        grid.history_size(),
        0,
        "three rows of content fit three lines"
    );

    // Cross-check against where the wide char actually sits.
    let total = grid.total_lines() as i32;
    let screen = grid.screen_lines() as i32;
    let wide_line = Line(2 - (total - screen));
    assert_eq!(grid[wide_line][Column(0)], wide_cell('W'));
}

#[test]
fn grow_reflow_remap_tracks_unmerged_wide_char() {
    // The merge target has exactly one free column, so only a leading
    // spacer is appended and the wide char stays on its own row. The
    // remap must record the pushed remainder row, not the merge
    // target.
    let mut grid = Grid::<Square>::new(2, 4, 2);
    for (n, c) in "1234".chars().enumerate() {
        grid[Line(0)][Column(n)] = cell(c);
    }
    grid[Line(0)][Column(3)] = wrap_cell('4');
    grid[Line(1)][Column(0)] = wide_cell('W');
    grid[Line(1)][Column(1)] = spacer_cell();

    grid.track_reflow_remap = true;
    grid.resize(true, 2, 5);
    grid.track_reflow_remap = false;

    let remap = grid.reflow_remap.take().expect("remap must be recorded");
    assert_eq!(remap.base_abs, 0);
    assert_eq!(remap.new_pos, vec![0, 1]);
    assert_eq!(grid[Line(1)][Column(0)], wide_cell('W'));
}

#[test]
fn extras_sweep_resets_reclaim_cadence() {
    use crate::crosswords::square::{Extras, Hyperlink};

    let mut table = ExtrasTable::new();
    for i in 0..EXTRAS_RECLAIM_CADENCE {
        table.alloc(Extras {
            zerowidth: Vec::new(),
            hyperlink: Some(Hyperlink::new(Some(i.to_string()), i.to_string())),
            glyph: None,
        });
    }
    assert!(table.should_reclaim());

    // A sweep resets the cadence even when every slot stays live, so a
    // fully-live table can't re-walk the ring on every allocation.
    let live = vec![u64::MAX; ID_BITSET_WORDS];
    table.sweep_unmarked(&live);
    assert!(!table.should_reclaim());
}

#[test]
fn style_sweep_marks_cursor_template() {
    use crate::config::colors::{AnsiColor, NamedColor};
    use crate::crosswords::style::Style;

    let mut grid: Grid<Square> = Grid::new(4, 4, 10);

    // Intern a style that ends up referenced by nothing once the
    // template moves on: it must be swept.
    grid.set_template_style(Style {
        fg: AnsiColor::Named(NamedColor::Blue),
        ..Style::default()
    });
    grid.sync_template_style();
    let dead_id = grid.template_style_id();

    // The template's current style is a live root even when no cell
    // references it.
    grid.set_template_style(Style {
        fg: AnsiColor::Named(NamedColor::Red),
        ..Style::default()
    });
    grid.sync_template_style();
    let live_id = grid.template_style_id();

    grid.reclaim_styles();
    assert_eq!(
        grid.style_set.get(live_id).fg,
        AnsiColor::Named(NamedColor::Red)
    );
    assert_eq!(grid.style_set.get(dead_id), Style::default());
}

#[test]
fn extras_reclaim_keeps_ids_of_hidden_cached_rows() {
    use crate::crosswords::square::Extras;

    let mut grid: Grid<Square> = Grid::new(4, 2, 10);
    let id = grid.alloc_extras(Extras {
        zerowidth: vec!['\u{301}'],
        hyperlink: None,
        glyph: None,
    });
    grid[Line(3)][Column(0)].set_extras_id(Some(id));
    grid[Line(3)].has_extras = true;
    let dead = grid.alloc_extras(Extras {
        zerowidth: vec!['\u{302}'],
        hyperlink: None,
        glyph: None,
    });

    // Shrinking with the cursor at the top drops the bottom rows into
    // Storage's hidden cache; their extras must stay live while the
    // unreferenced slot is freed.
    grid.resize(false, 2, 2);
    grid.reclaim_extras();
    assert!(grid.extras_table.get(id).is_some());
    assert!(grid.extras_table.get(dead).is_none());
}

#[test]
fn row_hint_follows_reset_template() {
    use crate::config::colors::{AnsiColor, NamedColor};
    use crate::crosswords::style::Style;

    let mut grid: Grid<Square> = Grid::new(2, 4, 0);
    grid.set_template_style(Style {
        fg: AnsiColor::Named(NamedColor::Red),
        ..Style::default()
    });
    grid.sync_template_style();
    let styled_template = grid.cursor.template;
    assert!(styled_template.carries_style());

    let mut row: Row<Square> = Row::new(4);
    assert!(!row.has_styles);
    row.reset(&styled_template);
    assert!(row.has_styles);

    row.reset(&Square::default());
    assert!(!row.has_styles);
}

#[test]
fn row_hint_propagates_and_clears() {
    let mut styled: Row<Square> = Row::new(4);
    styled[Column(0)].set_style_id(9);
    styled.has_styles = true;

    let mut dst: Row<Square> = Row::new(4);
    dst.copy_from(&styled);
    assert!(dst.has_styles);

    dst.recycle(4);
    assert!(!dst.has_styles);
}

#[test]
fn row_splices_recompute_hint_exactly() {
    // Unstyled cells moving in must not pin the row into the sweep walk.
    let mut dst: Row<Square> = Row::new(2);
    let mut plain = vec![Square::default(), Square::default()];
    dst.append(&mut plain);
    assert!(!dst.has_styles);

    let mut styled_vec = vec![Square::default().with_style_id(3)];
    dst.append(&mut styled_vec);
    assert!(dst.has_styles);

    // append_front_of scans only the moved span.
    let mut src: Row<Square> = Row::new(4);
    src[Column(3)].set_style_id(5);
    src.has_styles = true;
    let mut dst2: Row<Square> = Row::new(1);
    dst2.append_front_of(&mut src, 2);
    assert!(!dst2.has_styles);
    let mut dst3: Row<Square> = Row::new(1);
    dst3.append_front_of(&mut src, 2);
    assert!(dst3.has_styles);

    // from_vec derives the hint from its contents.
    assert!(!Row::from_vec(vec![Square::default(); 3], 0).has_styles);
    assert!(Row::from_vec(vec![Square::default().with_style_id(1)], 1).has_styles);
}

#[test]
fn bg_only_cells_do_not_count_as_styled() {
    let mut bg = Square::default();
    bg.set_bg_rgb(10, 20, 30);
    assert!(!bg.carries_style());

    let mut row: Row<Square> = Row::new(2);
    let mut moved = vec![bg];
    row.append(&mut moved);
    assert!(!row.has_styles);
}

#[test]
fn resolver_fast_path_matches_slow_path() {
    use crate::config::colors::{AnsiColor, NamedColor};
    use crate::crosswords::style::Style;

    let mut grid: Grid<Square> = Grid::new(2, 3, 0);
    grid.set_template_style(Style {
        fg: AnsiColor::Named(NamedColor::Blue),
        ..Style::default()
    });
    grid.sync_template_style();
    let id = grid.template_style_id();

    // Styled row: a run of two styled cells between default ones.
    let mut styled: Row<Square> = Row::new(5);
    styled[Column(1)].set_style_id(id);
    styled[Column(2)].set_style_id(id);
    styled.has_styles = true;
    let mut out = Vec::new();
    grid.resolve_row_styles(&styled, &mut out);
    assert_eq!(out.len(), 5);
    assert_eq!(out[0], Style::default());
    assert_eq!(out[1].fg, AnsiColor::Named(NamedColor::Blue));
    assert_eq!(out[2].fg, AnsiColor::Named(NamedColor::Blue));
    assert_eq!(out[3], Style::default());
    assert_eq!(out[4], Style::default());

    // Unstyled row: the fast path must be indistinguishable.
    let plain: Row<Square> = Row::new(3);
    let mut fast = Vec::new();
    grid.resolve_row_styles(&plain, &mut fast);
    assert_eq!(fast, vec![Style::default(); 3]);
}

// `lines_evicted` is the absolute index of the oldest row still in the
// ring. It grows when a scroll at the cap pushes a row off, when the
// cap is lowered, and when the history is cleared.
#[test]
fn evictions_are_counted_at_the_cap() {
    let mut grid = Grid::<usize>::new(3, 1, 2);
    assert_eq!(grid.lines_evicted(), 0);
    for _ in 0..5 {
        grid.scroll_up(&(Line(0)..Line(3)), 1);
    }
    assert_eq!(grid.history_size(), 2, "history stops at the cap");
    assert_eq!(
        grid.lines_evicted(),
        3,
        "the three scrolls past the cap evicted a row each"
    );

    grid.update_history(1);
    assert_eq!(grid.history_size(), 1);
    assert_eq!(
        grid.lines_evicted(),
        4,
        "lowering the cap evicts the oldest"
    );

    grid.clear_history();
    assert_eq!(grid.history_size(), 0);
    assert_eq!(grid.lines_evicted(), 5, "clearing evicts what was left");

    // A scroll inside a sub region adds nothing to history and evicts nothing.
    grid.scroll_up(&(Line(1)..Line(3)), 1);
    assert_eq!(grid.lines_evicted(), 5);
}

// A reflow can produce more rows than the ring holds. The oldest fall
// off and count as evicted, like a scroll at the cap.
#[test]
fn reflow_past_the_cap_evicts_the_oldest_rows() {
    let mut grid = Grid::<Square>::new(1, 5, 2);
    for (i, c) in ['1', '2', '3', '4', '5'].into_iter().enumerate() {
        grid[Line(0)][Column(i)] = cell(c);
    }

    grid.resize(true, 1, 1);

    // Five rows wanted, three fit (one screen line plus two of history).
    assert_eq!(grid.total_lines(), 3);
    assert_eq!(grid.history_size(), 2);
    assert_eq!(grid.lines_evicted(), 2);
    assert_eq!(grid[Line(-2)][Column(0)], wrap_cell('3'));
    assert_eq!(grid[Line(-1)][Column(0)], wrap_cell('4'));
    assert_eq!(grid[Line(0)][Column(0)], cell('5'));
}

fn reflow_fixture() -> Grid<Square> {
    let mut grid = Grid::<Square>::new(3, 6, 5);
    for (line, text) in ["ab", "cde", "f"].into_iter().enumerate() {
        for (col, c) in text.chars().enumerate() {
            grid[Line(line as i32)][Column(col)] = cell(c);
        }
    }
    grid.cursor.pos = Pos::new(Line(2), Column(1));
    grid.saved_cursor.pos = Pos::new(Line(1), Column(3));
    grid
}

fn assert_same_grid(fast: &Grid<Square>, full: &Grid<Square>) {
    assert_eq!(fast.total_lines(), full.total_lines());
    assert_eq!(fast.screen_lines(), full.screen_lines());
    assert_eq!(fast.columns(), full.columns());
    assert_eq!(fast.cursor.pos, full.cursor.pos);
    assert_eq!(fast.cursor.should_wrap, full.cursor.should_wrap);
    assert_eq!(fast.saved_cursor.pos, full.saved_cursor.pos);
    let history = fast.history_size() as i32;
    for line in -history..fast.screen_lines() as i32 {
        let (a, b) = (&fast[Line(line)], &full[Line(line)]);
        assert_eq!(a.len(), b.len(), "row {line} width");
        for col in 0..a.len() {
            assert_eq!(a[Column(col)], b[Column(col)], "row {line} col {col}");
        }
    }
}

// The grow and shrink fast paths skip the full reflow when no row
// wraps or overflows. They must land on the same grid the full reflow
// does; `track_reflow_remap` forces the full path. Both widths keep
// every row within its occupancy, so `fast` takes the fast path.
#[test]
fn reflow_fast_paths_match_the_full_reflow() {
    for columns in [8usize, 4] {
        let mut fast = reflow_fixture();
        let mut full = reflow_fixture();
        full.track_reflow_remap = true;
        fast.resize(true, 3, columns);
        full.resize(true, 3, columns);
        assert!(full.reflow_remap.is_some(), "the full path ran");
        assert_same_grid(&fast, &full);

        // And back again from the result.
        full.track_reflow_remap = true;
        fast.resize(true, 3, 6);
        full.resize(true, 3, 6);
        assert_same_grid(&fast, &full);
    }
}

// A position captured before a resize can point past the live grid.
// `next` already ends the iteration there; `prev` must too.
#[test]
fn prev_on_a_stale_position_ends_instead_of_panicking() {
    let grid = Grid::<Square>::new(2, 5, 0);
    let past_the_row = Pos::new(Line(0), Column(9));
    assert!(grid.iter_from(past_the_row).next().is_none());
    assert!(grid.iter_from(past_the_row).prev().is_none());

    let past_the_screen = Pos::new(Line(5), Column(0));
    assert!(grid.iter_from(past_the_screen).next().is_none());
    assert!(grid.iter_from(past_the_screen).prev().is_none());

    // A live position still walks backwards to the start and stops.
    let mut it = grid.iter_from(Pos::new(Line(0), Column(1)));
    assert_eq!(it.prev().map(|i| i.pos), Some(Pos::new(Line(0), Column(0))));
    assert!(it.prev().is_none());

    // Wrapping back onto a shorter row enters it at its real end. The
    // forward walk pays for no such row, since none exists today: past
    // its end it stops like any stale position.
    let mut grid = Grid::<Square>::new(2, 5, 0);
    grid.raw[Line(0)].shrink(3);
    let mut it = grid.iter_from(Pos::new(Line(1), Column(0)));
    assert_eq!(it.prev().map(|i| i.pos), Some(Pos::new(Line(0), Column(2))));
    assert!(it.next().is_none());
}

fn fill(grid: &mut Grid<Square>, line: i32, text: &str, wrap: bool) {
    let last = text.chars().count() - 1;
    for (col, c) in text.chars().enumerate() {
        grid[Line(line)][Column(col)] = if wrap && col == last {
            wrap_cell(c)
        } else {
            cell(c)
        };
    }
}

fn text_of(grid: &Grid<Square>, line: i32) -> String {
    let row = &grid[Line(line)];
    (0..row.len())
        .map(|c| row[Column(c)].c())
        .collect::<String>()
        .trim_end_matches('\0')
        .to_string()
}

// A blank row right under a line that wraps is that line's continuation:
// the wrapped tail lands in it, so it cannot pay for an added row. With
// it counted as room, the cursor was moved for a row that was never
// popped and ended one row under its text.
#[test]
fn a_blank_continuation_row_is_not_room() {
    let mut grid = Grid::<Square>::new(6, 10, 10);
    fill(&mut grid, 0, "xxxxxxxxxx", true);
    fill(&mut grid, 1, "xxxxxxxxxx", true);
    fill(&mut grid, 2, "xxxxxxxxxx", false);
    fill(&mut grid, 3, "abcdefghij", true);
    // Rows 4 (the continuation of row 3) and 5 are blank.
    grid.cursor.pos = Pos::new(Line(3), Column(3));

    grid.resize(true, 6, 7);

    assert_eq!(
        grid.history_size(),
        1,
        "one blank row paid, one row went up"
    );
    assert_eq!(text_of(&grid, -1), "xxxxxxx");
    assert_eq!(text_of(&grid, 3), "xx");
    assert_eq!(text_of(&grid, 4), "abcdefg");
    assert_eq!(text_of(&grid, 5), "hij");
    assert_eq!(grid.cursor.pos, Pos::new(Line(4), Column(3)));
    assert_eq!(grid[grid.cursor.pos].c(), 'd');
}

// A wide char at the seam stays behind its spacer when the row above
// takes the cells before it, so one cell fewer moves than fit. A cursor
// on a moved cell lands after the cells the row above already had.
#[test]
fn a_cursor_before_a_displaced_wide_char_rejoins_on_its_cell() {
    let mut grid = Grid::<Square>::new(2, 9, 0);
    fill(&mut grid, 0, "abcdefgh", false);
    let mut leading = spacer_cell();
    leading.set_wide(crate::crosswords::square::Wide::LeadingSpacer);
    leading.set_wrapline(true);
    grid[Line(0)][Column(8)] = leading;
    grid[Line(1)][Column(0)] = cell('x');
    grid[Line(1)][Column(1)] = wide_cell('\u{4e2d}');
    grid[Line(1)][Column(2)] = spacer_cell();
    grid.cursor.pos = Pos::new(Line(1), Column(0));

    grid.resize(true, 2, 10);

    assert_eq!(grid[Line(0)][Column(8)], cell('x'));
    assert!(matches!(
        grid[Line(0)][Column(9)].wide(),
        crate::crosswords::square::Wide::LeadingSpacer
    ));
    assert_eq!(grid[Line(1)][Column(0)], wide_cell('\u{4e2d}'));
    assert_eq!(grid.cursor.pos, Pos::new(Line(0), Column(8)));
    assert_eq!(grid[grid.cursor.pos].c(), 'x');
}

// Rows popped to pay for added rows are gone for the image remap too.
#[test]
fn popped_rows_leave_no_remap_entry() {
    let mut grid = Grid::<Square>::new(3, 10, 5);
    fill(&mut grid, 0, "abcdefghij", false);
    grid.cursor.pos = Pos::new(Line(0), Column(3));
    grid.track_reflow_remap = true;

    grid.resize(true, 3, 4);

    let remap = grid.reflow_remap.take().expect("the full path ran");
    assert_eq!(remap.new_pos, vec![0, -1, -1]);
    assert_eq!(grid.history_size(), 0);
    assert_eq!(text_of(&grid, 2), "ij");
}

// A viewport scrolled into history is anchored at its bottom row. When
// the rows popped by a shrink are all under it, that row is still its
// bottom row afterwards and the offset shrinks by the popped rows.
#[test]
fn a_scrolled_viewport_follows_its_bottom_row_when_rows_under_it_are_popped() {
    let mut grid = Grid::<Square>::new(4, 10, 5);
    for word in ["gggg", "hhhh"] {
        fill(&mut grid, 0, word, false);
        grid.scroll_up(&(Line(0)..Line(4)), 1);
    }
    fill(&mut grid, 0, "abcdefghij", false);
    grid.cursor.pos = Pos::new(Line(0), Column(3));
    assert_eq!(grid.history_size(), 2);
    grid.scroll_display(Scroll::Delta(2));
    assert_eq!(grid.display_offset(), 2, "the viewport ends on a blank row");

    grid.resize(true, 4, 4);

    assert_eq!(
        grid.history_size(),
        2,
        "the two blank rows paid for the two added"
    );
    assert_eq!(
        grid.display_offset(),
        0,
        "both popped rows were under the viewport"
    );
    assert_eq!(text_of(&grid, -2), "gggg");
    assert_eq!(text_of(&grid, 0), "abcd");
    assert_eq!(text_of(&grid, 2), "ij");
    assert_eq!(text_of(&grid, 3), "", "the viewport still ends on it");
    assert_eq!(grid.cursor.pos, Pos::new(Line(0), Column(3)));
}

// A grow that gives rows back at the bottom while the viewport is
// scrolled into history: the viewport keeps showing the same rows, as
// it does when a shrink pops rows under it.
#[test]
fn a_scrolled_viewport_stays_put_when_rows_are_given_back() {
    let mut grid = Grid::<Square>::new(4, 4, 10);
    for word in ["gggg", "hhhh", "iiii", "jjjj", "kkkk"] {
        fill(&mut grid, 0, word, false);
        grid.scroll_up(&(Line(0)..Line(4)), 1);
    }
    fill(&mut grid, 0, "abcd", true);
    fill(&mut grid, 1, "efgh", true);
    fill(&mut grid, 2, "ij", false);
    grid.cursor.pos = Pos::new(Line(2), Column(2));
    assert_eq!(grid.history_size(), 5);
    grid.scroll_display(Scroll::Delta(5));
    assert_eq!(grid.display_offset(), 5);
    assert_eq!(text_of(&grid, -5), "gggg", "the viewport starts at gggg");

    grid.resize(true, 4, 10);

    assert_eq!(
        grid.history_size(),
        5,
        "no history row slid onto the screen"
    );
    assert_eq!(text_of(&grid, 0), "abcdefghij");
    assert_eq!(text_of(&grid, 1), "");
    assert_eq!(grid.cursor.pos, Pos::new(Line(0), Column(9)));
    assert_eq!(grid.display_offset(), 5);
    assert_eq!(
        text_of(&grid, -5),
        "gggg",
        "the viewport still starts at gggg"
    );
}

// A line whose head is in history and whose tail is on the screen was
// visible, so a grow that joins it is not sliding history onto the
// screen: the joined row stays where its tail was.
#[test]
fn a_line_straddling_the_top_of_the_screen_stays_visible_after_a_grow() {
    let mut grid = Grid::<Square>::new(4, 2, 10);
    fill(&mut grid, 0, "ab", true);
    grid.scroll_up(&(Line(0)..Line(4)), 1);
    fill(&mut grid, 0, "cd", true);
    fill(&mut grid, 1, "e", false);
    fill(&mut grid, 2, "x", false);
    grid.cursor.pos = Pos::new(Line(2), Column(1));
    assert_eq!(grid.history_size(), 1);

    grid.resize(true, 4, 6);

    assert_eq!(grid.history_size(), 0);
    assert_eq!(text_of(&grid, 0), "abcde");
    assert_eq!(text_of(&grid, 1), "x");
    assert_eq!(text_of(&grid, 2), "");
    assert_eq!(grid.cursor.pos, Pos::new(Line(1), Column(1)));
}

// A cursor on the top row whose cells join a row in history: the
// joined row is pulled down through the blank rows at the bottom, one
// row, so the cursor stays on its character.
#[test]
fn a_top_row_cursor_pulls_its_joined_row_down_through_blank_rows() {
    let mut grid = Grid::<Square>::new(4, 5, 10);
    fill(&mut grid, 0, "abcde", true);
    grid.scroll_up(&(Line(0)..Line(4)), 1);
    fill(&mut grid, 0, "fghij", false);
    grid.cursor.pos = Pos::new(Line(0), Column(1));
    assert_eq!(grid[grid.cursor.pos].c(), 'g');

    grid.resize(true, 4, 7);

    assert_eq!(grid.history_size(), 0, "one blank row was dropped");
    assert_eq!(text_of(&grid, 0), "abcdefg");
    assert!(grid[Line(0)][Column(6)].wrapline());
    assert_eq!(text_of(&grid, 1), "hij");
    assert_eq!(text_of(&grid, 3), "");
    assert_eq!(grid.cursor.pos, Pos::new(Line(0), Column(6)));
    assert_eq!(grid[grid.cursor.pos].c(), 'g');
}

// `display_iter` starts one row above the viewport so that the first
// `next` lands on its first cell, also when the viewport is scrolled to
// the very top of history.
#[test]
fn display_iter_starts_at_the_top_of_the_viewport() {
    let mut grid = Grid::<Square>::new(2, 3, 5);
    fill(&mut grid, 0, "abc", false);
    fill(&mut grid, 1, "xyz", false);
    let visible = |grid: &Grid<Square>| -> String {
        grid.display_iter().map(|cell| cell.square.c()).collect()
    };
    assert_eq!(visible(&grid), "abcxyz", "no history at all");

    grid.scroll_up(&(Line(0)..Line(2)), 1);
    fill(&mut grid, 1, "def", false);
    assert_eq!(visible(&grid), "xyzdef");
    grid.scroll_display(Scroll::Delta(1));
    assert_eq!(visible(&grid), "abcxyz", "scrolled to the top of history");
}

mod incremental_style_reclamation_tests {
    use super::*;
    use crate::config::colors::{AnsiColor, ColorRgb};
    use crate::crosswords::style::{Style, DEFAULT_STYLE_ID};
    use std::collections::HashSet;

    fn rgb_style(n: usize) -> Style {
        Style {
            fg: AnsiColor::Spec(ColorRgb {
                r: (n & 0xFF) as u8,
                g: ((n >> 8) & 0xFF) as u8,
                b: ((n >> 16) & 0xFF) as u8,
            }),
            ..Style::default()
        }
    }

    fn intern_on_grid(grid: &mut Grid<Square>, style: Style) -> StyleId {
        grid.set_template_style(style);
        grid.sync_template_style();
        grid.template_style_id()
    }

    fn write_styled_row(grid: &mut Grid<Square>, line: i32, id: StyleId) {
        let cols = grid.columns();
        for col in 0..cols {
            let mut sq = Square::from_char('x');
            sq.set_style_id(id);
            grid[Line(line)][Column(col)] = sq;
        }
        grid[Line(line)].has_styles = id != DEFAULT_STYLE_ID;
    }

    fn assert_non_visible_oracle(grid: &Grid<Square>) {
        let set = grid.style_set_ref();
        assert_eq!(set.non_visible_refs_len(), set.len());
        let mut expected = vec![0u32; set.len()];
        for row in grid.raw.rows() {
            for sq in &row.inner {
                if let Some(id) = sq.style_id_for_reclaim() {
                    assert!(
                        row.has_styles,
                        "row with !has_styles still carries styled cell id {id}"
                    );
                    expected[id as usize] += 1;
                }
            }
        }
        for line in 0..grid.screen_lines() as i32 {
            let row = &grid.raw[Line(line)];
            for sq in &row.inner {
                if let Some(id) = sq.style_id_for_reclaim() {
                    assert!(
                        row.has_styles,
                        "visible row {line} with !has_styles still carries styled cell id {id}"
                    );
                    expected[id as usize] -= 1;
                }
            }
        }
        for (id, &exp) in expected.iter().enumerate() {
            assert_eq!(
                set.non_visible_refcount(id as StyleId),
                exp,
                "non_visible_refcount mismatch for style id {id}"
            );
        }
    }

    fn enable_tracking(grid: &mut Grid<Square>) {
        grid.set_sweep_high_water_for_test(1);
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
    }

    #[test]
    fn alt_screen_shrink_scroll_down_reclaim_grow_preserves_cached_row_styles() {
        // Alt screen: max_scroll_limit == 0.
        let mut grid = Grid::<Square>::new(6, 4, 0);
        grid.set_sweep_high_water_for_test(1);
        let style_a = rgb_style(101);
        let style_b = rgb_style(202);
        let id_a = intern_on_grid(&mut grid, style_a);
        let id_b = intern_on_grid(&mut grid, style_b);

        // Place style_a on rows 0..3 and style_b on rows 3..6.
        for r in 0..3 {
            write_styled_row(&mut grid, r, id_a);
        }
        for r in 3..6 {
            write_styled_row(&mut grid, r, id_b);
        }
        // Reset template so neither style is held only by the cursor template.
        intern_on_grid(&mut grid, Style::default());

        // Shrink height: bottom rows (style_b) move into hidden cache (inner.len() > len).
        grid.resize(false, 3, 4);
        // Reclaim once to clear resync from resize so scroll_down runs incrementally.
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());

        // Scroll down by 1 three times (reclaiming between steps so the
        // bounded-cost cutoff does not mask scroll_down's incremental hooks)
        // until ALL style_a rows move fully into the hidden cache and none
        // remain on visible lines.
        grid.scroll_down(&(Line(0)..Line(3)), 1);
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);
        grid.reclaim_styles();
        grid.scroll_down(&(Line(0)..Line(3)), 1);
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);
        grid.reclaim_styles();
        grid.scroll_down(&(Line(0)..Line(3)), 1);
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);

        // Reclaim styles while style_a lives ONLY in hidden cached rows, then intern
        // a brand-new style to verify id_a was neither freed nor reused (F5).
        grid.reclaim_styles();
        assert_non_visible_oracle(&grid);
        let style_c = rgb_style(303);
        let id_c = intern_on_grid(&mut grid, style_c);
        assert_ne!(
            id_c, id_a,
            "hidden-cached style_a id was prematurely freed and reused"
        );
        let cached_a_cells = grid
            .raw
            .rows()
            .flat_map(|row| row.inner.iter())
            .filter(|sq| sq.style_id_for_reclaim() == Some(id_a))
            .count();
        assert!(cached_a_cells > 0, "expected style_a cells in hidden cache");
        for row in grid.raw.rows() {
            for sq in &row.inner {
                if sq.style_id_for_reclaim() == Some(id_a) {
                    assert_eq!(grid.style_of(sq), style_a);
                }
            }
        }

        // Grow back to 6 lines and verify every non-default cell resolves to its real style.
        grid.resize(false, 6, 4);
        for line in 0..6 {
            for col in 0..4 {
                let sq = grid[Line(line)][Column(col)];
                if let Some(id) = sq.style_id_checked() {
                    if id != DEFAULT_STYLE_ID {
                        let resolved = grid.style_of(&sq);
                        assert!(
                            resolved == style_a
                                || resolved == style_b
                                || resolved == style_c,
                            "cached row style was freed/corrupted: got {resolved:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn pooled_rows_after_reflow_and_clear_history_do_not_corrupt_reused_style_ids() {
        let mut grid = Grid::<Square>::new(4, 6, 50);
        grid.set_sweep_high_water_for_test(1);
        for i in 1..=30 {
            let id = intern_on_grid(&mut grid, rgb_style(i));
            write_styled_row(&mut grid, 0, id);
            grid.scroll_up(&(Line(0)..Line(4)), 1);
        }
        // Reflow + clear_history populates Storage::free pool.
        grid.resize(true, 4, 3);
        grid.clear_history();
        intern_on_grid(&mut grid, Style::default());
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);

        // Scroll again so Storage::initialize recycles pooled rows.
        let fresh_style = rgb_style(9999);
        let fresh_id = intern_on_grid(&mut grid, fresh_style);
        for _ in 0..20 {
            write_styled_row(&mut grid, 0, fresh_id);
            grid.scroll_up(&(Line(0)..Line(4)), 1);
        }
        assert_non_visible_oracle(&grid);
        grid.reclaim_styles();
        assert_eq!(grid.style_of(&grid[Line(-1)][Column(0)]), fresh_style);
        assert_non_visible_oracle(&grid);
    }

    #[test]
    fn cursor_and_saved_cursor_template_styles_reclaimed_after_change_across_sweeps() {
        let mut grid = Grid::<Square>::new(4, 4, 10);
        let s_cursor = rgb_style(11);
        let s_saved = rgb_style(22);

        let id_saved = intern_on_grid(&mut grid, s_saved);
        grid.saved_cursor = grid.cursor.clone();

        let id_cursor = intern_on_grid(&mut grid, s_cursor);

        // Sweep 1: both template ids are live only in cursor / saved_cursor.
        grid.reclaim_styles();
        assert_eq!(grid.styles()[id_cursor as usize], s_cursor);
        assert_eq!(grid.styles()[id_saved as usize], s_saved);

        // Move both templates back to default.
        intern_on_grid(&mut grid, Style::default());
        grid.saved_cursor = grid.cursor.clone();

        // Sweep 2: both ids must now be reclaimed (not leaked across sweeps).
        grid.reclaim_styles();
        assert_eq!(grid.style_set_ref().get(id_cursor), Style::default());
        assert_eq!(grid.style_set_ref().get(id_saved), Style::default());
    }

    #[test]
    fn full_resync_rebuilds_exact_counts_and_deduped_candidates() {
        let mut grid = Grid::<Square>::new(4, 4, 20);
        grid.set_sweep_high_water_for_test(1);
        let shared = rgb_style(1);
        let vis_only = rgb_style(2);
        let hist_only = rgb_style(3);
        let dead = rgb_style(4);

        let id_shared = intern_on_grid(&mut grid, shared);
        let id_hist = intern_on_grid(&mut grid, hist_only);
        let id_vis = intern_on_grid(&mut grid, vis_only);
        let id_dead = intern_on_grid(&mut grid, dead);
        intern_on_grid(&mut grid, Style::default());

        // Put shared and hist_only into scrollback.
        write_styled_row(&mut grid, 0, id_shared);
        grid.scroll_up(&(Line(0)..Line(4)), 1);
        write_styled_row(&mut grid, 0, id_hist);
        grid.scroll_up(&(Line(0)..Line(4)), 1);
        // Put shared and vis_only on visible rows.
        write_styled_row(&mut grid, 0, id_shared);
        write_styled_row(&mut grid, 1, id_vis);

        // Trigger full resync via resize.
        grid.resize(false, 4, 4);
        assert!(grid.styles_need_resync());

        let before_resync = grid.last_reclaim_stats.resync_count;
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        assert_eq!(grid.last_reclaim_stats.resync_count, before_resync + 1);
        assert_eq!(grid.style_set_ref().evicted_zero_candidates(), 0);
        assert_eq!(grid.style_set_ref().get(id_dead), Style::default());

        // Exact counts: id_shared has 4 non-visible cells, id_hist has 4, id_vis has 0.
        assert_eq!(grid.style_set_ref().non_visible_refcount(id_shared), 4);
        assert_eq!(grid.style_set_ref().non_visible_refcount(id_hist), 4);
        assert_eq!(grid.style_set_ref().non_visible_refcount(id_vis), 0);
        assert_non_visible_oracle(&grid);

        // Zero duplicate entries in zero_candidates.
        let cands = grid.style_set_ref().zero_candidates();
        let uniq: HashSet<StyleId> = cands.iter().copied().collect();
        assert_eq!(
            cands.len(),
            uniq.len(),
            "duplicate entries in zero_candidates"
        );
        assert!(uniq.contains(&id_vis));

        // Subsequent sweep is incremental (resync_count unchanged) and clean.
        grid.reclaim_styles();
        assert_eq!(grid.last_reclaim_stats.resync_count, before_resync + 1);
        assert_non_visible_oracle(&grid);
    }

    fn saturate_grid_cleanly(
        lines: usize,
        cols: usize,
        history: usize,
    ) -> (Grid<Square>, usize) {
        let mut grid = Grid::<Square>::new(lines, cols, history);
        let mut next_style = 1usize;
        while grid.styles().len() < u16::MAX as usize {
            for col in 0..cols {
                let id = intern_on_grid(&mut grid, rgb_style(next_style));
                next_style += 1;
                let mut sq = Square::from_char('a');
                sq.set_style_id(id);
                grid[Line(0)][Column(col)] = sq;
                grid[Line(0)].has_styles = true;
                if grid.styles().len() >= u16::MAX as usize {
                    break;
                }
            }
            grid.scroll_up(&(Line(0)..Line(lines as i32)), 1);
        }
        // Drain any remaining free slots so the table is genuinely saturated.
        while !grid.style_set_ref().is_saturated() {
            let id = intern_on_grid(&mut grid, rgb_style(next_style));
            next_style += 1;
            if id != DEFAULT_STYLE_ID {
                grid[Line(0)][Column(0)] = Square::from_char('a').with_style_id(id);
                grid[Line(0)].has_styles = true;
                grid.scroll_up(&(Line(0)..Line(lines as i32)), 1);
            }
        }
        // Run one sweep at saturation so `novel_since_sweep == 0` and
        // `evicted_zero_candidates == 0` -> `should_sweep()` is FALSE (F2a).
        grid.reclaim_styles();
        assert!(grid.style_set_ref().is_saturated());
        assert!(!grid.style_set_ref().should_sweep());
        (grid, next_style)
    }

    #[test]
    fn saturated_table_recovers_on_first_novel_intern_after_clear_history() {
        // Test both a small grid (history > MAX_CACHE_SIZE) and a wide 54x191 grid
        // where 350 dense lines saturate u16::MAX with history <= MAX_CACHE_SIZE (F2a, F2b).
        for (lines, cols, history) in [(4usize, 40usize, 2000usize), (54, 191, 10_000)] {
            let (mut grid, next_style) = saturate_grid_cleanly(lines, cols, history);
            // Normal sweep trigger must NOT be armed before clear_history (kills m11).
            assert!(
                !grid.style_set_ref().should_sweep(),
                "({lines}x{cols}): should_sweep must be false before clear_history"
            );

            grid.clear_history();
            grid.reset_region(..);
            assert!(
                !grid.style_set_ref().should_sweep(),
                "({lines}x{cols}): should_sweep must still be false after clear_history"
            );
            assert!(grid.styles_need_resync());

            let recovered_style = rgb_style(next_style + 100);
            let recovered_id = intern_on_grid(&mut grid, recovered_style);
            assert_ne!(
                recovered_id, DEFAULT_STYLE_ID,
                "({lines}x{cols}): first novel intern after clear_history on a saturated table must recover immediately"
            );
            assert_eq!(grid.style_set_ref().get(recovered_id), recovered_style);
            assert_non_visible_oracle(&grid);
        }
    }

    #[test]
    fn saturated_table_recovers_after_update_history_shrink_on_wide_grid() {
        // Wide 54x191 grid saturates in ~350 lines (<= MAX_CACHE_SIZE). Lowering
        // max_scroll_limit via update_history(0) must release those styles too.
        let (mut grid, next_style) = saturate_grid_cleanly(54, 191, 10_000);
        assert!(!grid.style_set_ref().should_sweep());

        grid.update_history(0);
        grid.reset_region(..);
        assert!(!grid.style_set_ref().should_sweep());

        let recovered_style = rgb_style(next_style + 200);
        let recovered_id = intern_on_grid(&mut grid, recovered_style);
        assert_ne!(
            recovered_id, DEFAULT_STYLE_ID,
            "first novel intern after update_history(0) on a wide saturated grid must recover"
        );
        assert_eq!(grid.style_set_ref().get(recovered_id), recovered_style);
        assert_non_visible_oracle(&grid);
    }

    fn assert_grids_cells_equal(a: &Grid<Square>, b: &Grid<Square>) {
        assert_eq!(a.history_size(), b.history_size());
        assert_eq!(a.screen_lines(), b.screen_lines());
        assert_eq!(a.columns(), b.columns());
        let hist = a.history_size() as i32;
        let screen = a.screen_lines() as i32;
        for line in -hist..screen {
            for col in 0..a.columns() {
                let sa = &a[Line(line)][Column(col)];
                let sb = &b[Line(line)][Column(col)];
                assert_eq!(sa.c(), sb.c(), "char mismatch at ({line}, {col})");
                assert_eq!(
                    a.style_of(sa),
                    b.style_of(sb),
                    "style mismatch at ({line}, {col})"
                );
            }
        }
    }

    #[test]
    fn scroll_up_positions_exceeding_screen_lines_sets_resync_without_panic() {
        // F1a + F8: valid on base commit; must not panic in debug or release and
        // must leave every active cell (-history..screen_lines) identical to an
        // untracked twin grid immediately after scroll_up (before any reset).
        let mut grid = Grid::<Square>::new(4, 4, 100);
        let mut twin = Grid::<Square>::new(4, 4, 100);
        enable_tracking(&mut grid);
        let s = rgb_style(77);
        let id = intern_on_grid(&mut grid, s);
        let twin_id = intern_on_grid(&mut twin, s);
        write_styled_row(&mut grid, 0, id);
        write_styled_row(&mut twin, 0, twin_id);
        grid[Line(1)][Column(1)] = Square::from_char('q');
        twin[Line(1)][Column(1)] = Square::from_char('q');
        intern_on_grid(&mut grid, Style::default());
        intern_on_grid(&mut twin, Style::default());

        grid.scroll_up(&(Line(0)..Line(4)), 6);
        twin.scroll_up(&(Line(0)..Line(4)), 6);
        assert!(grid.styles_need_resync());
        assert!(twin.styles_need_resync());
        assert_grids_cells_equal(&grid, &twin);

        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);
    }

    #[test]
    fn scroll_up_positions_exceeding_subregion_end_sets_resync_and_preserves_oracle() {
        // F1b + F8: region.start == 0 and region.end < positions <= screen_lines.
        // Compare against an untracked twin grid immediately after scroll_up
        // before any reset_region (kills r7d/r7e).
        let mut grid = Grid::<Square>::new(6, 4, 100);
        let mut twin = Grid::<Square>::new(6, 4, 100);
        enable_tracking(&mut grid);
        let s_fixed = rgb_style(88);
        let s_tmpl = rgb_style(99);
        let id_fixed = intern_on_grid(&mut grid, s_fixed);
        let twin_fixed = intern_on_grid(&mut twin, s_fixed);
        write_styled_row(&mut grid, 0, id_fixed);
        write_styled_row(&mut twin, 0, twin_fixed);
        write_styled_row(&mut grid, 3, id_fixed);
        write_styled_row(&mut twin, 3, twin_fixed);
        grid[Line(4)][Column(2)] = Square::from_char('F');
        twin[Line(4)][Column(2)] = Square::from_char('F');
        let id_tmpl = intern_on_grid(&mut grid, s_tmpl);
        let _ = intern_on_grid(&mut twin, s_tmpl);

        grid.scroll_up(&(Line(0)..Line(3)), 4);
        twin.scroll_up(&(Line(0)..Line(3)), 4);
        assert!(grid.styles_need_resync());
        assert_grids_cells_equal(&grid, &twin);

        // Clear visible rows and template, then reclaim: Line(-1) was reset with
        // id_tmpl so id_tmpl MUST remain live and oracle counts must match exactly.
        intern_on_grid(&mut grid, Style::default());
        grid.reset_region(..);
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        assert_eq!(
            grid.style_of(&grid[Line(-1)][Column(0)]),
            s_tmpl,
            "template style written to Line(-1) must not be freed"
        );
        assert_eq!(grid.style_set_ref().get(id_tmpl), s_tmpl);
        assert_non_visible_oracle(&grid);
    }

    #[test]
    fn sweep_count_bounded_under_saturation_with_retained_candidates() {
        const SWEEP_MIN_NOVEL: usize = 4096;
        const EVICTED_SWEEP_THRESHOLD: usize = 256;

        // Part 1: Saturation without evictions — 100k novel interns with live scrollback.
        let mut grid = Grid::<Square>::new(4, 70, 1200);
        let mut next_style = 1usize;
        while grid.styles().len() < u16::MAX as usize {
            for col in 0..70 {
                let id = intern_on_grid(&mut grid, rgb_style(next_style));
                next_style += 1;
                let mut sq = Square::from_char('a');
                sq.set_style_id(id);
                grid[Line(0)][Column(col)] = sq;
                grid[Line(0)].has_styles = true;
                if grid.styles().len() >= u16::MAX as usize {
                    break;
                }
            }
            grid.scroll_up(&(Line(0)..Line(4)), 1);
        }
        // Keep a retained visible style + cursor template active.
        let vis_id = grid[Line(-1)][Column(0)].style_id();
        write_styled_row(&mut grid, 1, vis_id);

        let sweeps_before = grid.last_reclaim_stats.sweep_count;
        let resyncs_before = grid.last_reclaim_stats.resync_count;
        let novel_interns = 100_000usize;
        for _ in 0..novel_interns {
            let _ = intern_on_grid(&mut grid, rgb_style(next_style));
            next_style += 1;
        }
        let sweeps = grid.last_reclaim_stats.sweep_count - sweeps_before;
        let resyncs = grid.last_reclaim_stats.resync_count - resyncs_before;
        let bound = novel_interns / SWEEP_MIN_NOVEL + resyncs + 1;
        assert!(
            sweeps <= bound,
            "sweep_count ({sweeps}) exceeded bound ({bound}) without evictions"
        );

        // Part 2: Saturation with evictions — scrolling off styled rows triggers
        // eviction-driven recovery well before SWEEP_MIN_NOVEL (4096) novel interns.
        let sweeps_before_evict = grid.last_reclaim_stats.sweep_count;
        let resyncs_before_evict = grid.last_reclaim_stats.resync_count;
        // Fill history to cap + push past MAX_CACHE_SIZE so styled rows recycle out.
        let mut evicted_rows = 0usize;
        for _ in 0..2400 {
            grid.scroll_up(&(Line(0)..Line(4)), 1);
            evicted_rows += 1;
        }
        // Fewer than SWEEP_MIN_NOVEL novel interns should now recover via evicted_zero_candidates.
        let mut recovered = false;
        let mut evict_novel = 0usize;
        for _ in 0..512 {
            let id = intern_on_grid(&mut grid, rgb_style(next_style));
            next_style += 1;
            evict_novel += 1;
            if id != DEFAULT_STYLE_ID {
                recovered = true;
                break;
            }
        }
        assert!(
            recovered,
            "saturated table should recover from evictions within 512 novel interns"
        );
        let evict_sweeps = grid.last_reclaim_stats.sweep_count - sweeps_before_evict;
        let evict_resyncs = grid.last_reclaim_stats.resync_count - resyncs_before_evict;
        let max_evicted_zero_events = evicted_rows * 70;
        let evict_bound = evict_novel / SWEEP_MIN_NOVEL
            + max_evicted_zero_events / EVICTED_SWEEP_THRESHOLD
            + evict_resyncs
            + 1;
        assert!(
            evict_sweeps <= evict_bound,
            "sweep_count ({evict_sweeps}) exceeded bound ({evict_bound}) with evictions"
        );

        // Part 3 (F4, kills m12): Interleaved saturation loop where each scroll_up
        // causes 1 non-visible style refcount to drop to 0 while that style stays
        // pinned on a visible row (so `freed == 0` and `is_saturated()` stays true).
        // With EVICTED_SWEEP_THRESHOLD = 1 this would sweep on every single step
        // (2048 sweeps > bound 9).
        let mut thrash = Grid::<Square>::new(5, 16_400, 0);
        let mut tid = 1usize;
        'fill: for row in 1..5i32 {
            for col in 0..16_400 {
                if thrash.style_set_ref().is_saturated() {
                    break 'fill;
                }
                let id = intern_on_grid(&mut thrash, rgb_style(tid));
                tid += 1;
                if id != DEFAULT_STYLE_ID {
                    thrash[Line(row)][Column(col)] =
                        Square::from_char('a').with_style_id(id);
                    thrash[Line(row)].has_styles = true;
                }
            }
        }
        intern_on_grid(&mut thrash, Style::default());
        thrash.reclaim_styles();
        assert!(thrash.style_set_ref().is_saturated());
        assert!(!thrash.style_set_ref().should_sweep());

        let pinned = thrash[Line(2)][Column(0)].style_id();
        let sweeps_before_thrash = thrash.last_reclaim_stats.sweep_count;
        let resyncs_before_thrash = thrash.last_reclaim_stats.resync_count;
        const ITERS: usize = 2_048;
        for _ in 0..ITERS {
            // Put 1 cell of `pinned` on Line(0); scroll_up on region 0..1 (1-row
            // top-anchored region) adds +1 then removes -1 on `pinned` (1 zero-transition),
            // leaving Lines 1..=4 untouched so all 65,534 styles remain live (freed == 0).
            thrash[Line(0)][Column(0)] = Square::from_char('p').with_style_id(pinned);
            thrash[Line(0)].has_styles = true;
            thrash.scroll_up(&(Line(0)..Line(1)), 1);
            let _ = intern_on_grid(&mut thrash, rgb_style(tid));
            tid += 1;
        }
        let thrash_sweeps = thrash.last_reclaim_stats.sweep_count - sweeps_before_thrash;
        let thrash_resyncs =
            thrash.last_reclaim_stats.resync_count - resyncs_before_thrash;
        let thrash_bound = ITERS / SWEEP_MIN_NOVEL
            + ITERS / EVICTED_SWEEP_THRESHOLD
            + thrash_resyncs
            + 1;
        assert!(
            thrash_sweeps <= thrash_bound,
            "interleaved saturation sweep_count ({thrash_sweeps}) exceeded bound ({thrash_bound})"
        );
        assert!(
            thrash_sweeps >= ITERS / EVICTED_SWEEP_THRESHOLD,
            "expected eviction threshold to fire during interleaved saturation (got {thrash_sweeps})"
        );
    }

    #[test]
    fn unstyled_rows_visit_zero_cells_during_scroll_and_reclaim() {
        let mut grid = Grid::<Square>::new(24, 80, 500);
        for _ in 0..600 {
            for col in 0..80 {
                grid[Line(0)][Column(col)] = Square::from_char('A');
            }
            assert!(!grid[Line(0)].has_styles);
            grid.scroll_up(&(Line(0)..Line(24)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, 0,
            "unstyled rows must visit 0 cells on boundary crossings"
        );
        grid.reclaim_styles();
        assert_eq!(
            grid.last_reclaim_stats.rows_visited, 0,
            "unstyled rows must visit 0 rows during reclaim_styles"
        );
        assert_eq!(
            grid.last_reclaim_stats.cells_visited, 0,
            "unstyled rows must visit 0 cells during reclaim_styles"
        );

        // Also verify !row.has_styles skips unstyled rows when tracking IS active (kills m13).
        enable_tracking(&mut grid);
        for _ in 0..20 {
            for col in 0..80 {
                grid[Line(0)][Column(col)] = Square::from_char('B');
            }
            assert!(!grid[Line(0)].has_styles);
            grid.scroll_up(&(Line(0)..Line(24)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, 0,
            "unstyled rows must visit 0 cells on boundary crossings even while tracking"
        );
        grid.reclaim_styles();
        assert_eq!(grid.last_reclaim_stats.rows_visited, 0);
        assert_eq!(grid.last_reclaim_stats.cells_visited, 0);
    }

    #[test]
    fn evicted_scrollback_row_reclaims_after_ring_recycle_small_and_large_caps() {
        for cap in [10usize, 1_000usize] {
            let mut grid = Grid::<Square>::new(4, 4, cap);
            enable_tracking(&mut grid);
            let target = rgb_style(4242);
            let target_id = intern_on_grid(&mut grid, target);
            write_styled_row(&mut grid, 0, target_id);
            intern_on_grid(&mut grid, Style::default());

            // Scroll the target row into scrollback.
            grid.scroll_up(&(Line(0)..Line(4)), 1);
            grid.reclaim_styles();
            assert_eq!(
                grid.style_set_ref().get(target_id),
                target,
                "cap={cap}: row in scrollback must stay live"
            );

            // Scroll past cap + MAX_CACHE_SIZE (1000) + screen_lines so the ring slot
            // rotates back into the viewport and is reset.
            for _ in 0..(cap + 1_010) {
                grid.scroll_up(&(Line(0)..Line(4)), 1);
            }
            assert_non_visible_oracle(&grid);
            grid.reclaim_styles();
            assert_eq!(
                grid.style_set_ref().get(target_id),
                Style::default(),
                "cap={cap}: recycled scrollback row's style must be reclaimed"
            );
        }
    }

    #[test]
    fn default_style_and_bg_only_cells_never_counted_or_freed() {
        // Part 1: unstyled row with bg-only cells visits 0 cells.
        let mut grid = Grid::<Square>::new(4, 6, 10);
        let mut bg_pal = Square::default();
        bg_pal.set_bg_palette(5);
        let mut bg_rgb = Square::default();
        bg_rgb.set_bg_rgb(3, 0, 20);

        grid[Line(0)][Column(0)] = Square::from_char('d');
        grid[Line(0)][Column(1)] = bg_pal;
        grid[Line(0)][Column(2)] = bg_rgb;
        grid.scroll_up(&(Line(0)..Line(4)), 1);
        grid.reclaim_styles();

        assert_eq!(
            grid.style_set_ref().non_visible_refcount(DEFAULT_STYLE_ID),
            0
        );
        assert!(!grid.style_set_ref().has_candidate_bit(DEFAULT_STYLE_ID));
        assert!(!grid
            .style_set_ref()
            .zero_candidates()
            .contains(&DEFAULT_STYLE_ID));
        assert_eq!(grid.style_set_ref().get(DEFAULT_STYLE_ID), Style::default());
        assert_eq!(grid.last_reclaim_stats.boundary_cells_visited, 0);
        assert_eq!(grid.last_reclaim_stats.cells_visited, 0);

        // Part 2 (F7 / kills r4a): with tracking active and a row holding
        // `has_styles == true`, bg-only cells whose raw bits 32..47 alias live
        // StyleIds (5 for bg_palette(5), 3 for bg_rgb(3, 0, 20)) must NOT be
        // counted, and those aliased StyleIds must be reclaimed.
        let mut tracked = Grid::<Square>::new(4, 6, 20);
        enable_tracking(&mut tracked);
        let ids: Vec<StyleId> = (1..=8)
            .map(|i| intern_on_grid(&mut tracked, rgb_style(i)))
            .collect();
        let id_1 = ids[0];
        let id_3 = ids[2];
        let id_5 = ids[4];
        assert_eq!(id_3, 3);
        assert_eq!(id_5, 5);
        intern_on_grid(&mut tracked, Style::default());

        tracked[Line(0)][Column(0)] = Square::from_char('s').with_style_id(id_1);
        tracked[Line(0)][Column(1)] = bg_pal;
        tracked[Line(0)][Column(2)] = bg_rgb;
        tracked[Line(0)][Column(3)] = Square::from_char('d');
        tracked[Line(0)].has_styles = true;
        tracked.scroll_up(&(Line(0)..Line(4)), 1);

        assert!(!tracked.styles_need_resync());
        assert_eq!(tracked.style_set_ref().non_visible_refcount(id_1), 1);
        assert_eq!(
            tracked.style_set_ref().non_visible_refcount(id_3),
            0,
            "bg_rgb(3, 0, 20) raw bits must not count toward StyleId 3"
        );
        assert_eq!(
            tracked.style_set_ref().non_visible_refcount(id_5),
            0,
            "bg_palette(5) raw bits must not count toward StyleId 5"
        );
        tracked.reclaim_styles();
        assert_non_visible_oracle(&tracked);
        // After reclaiming, id_3 and id_5 must be freed (either tombstoned or
        // truncated off the tail).
        assert!(
            (id_3 as usize) >= tracked.style_set_ref().len()
                || tracked.style_set_ref().is_tombstoned(id_3),
            "aliased StyleId 3 must be reclaimed"
        );
        assert!(
            (id_5 as usize) >= tracked.style_set_ref().len()
                || tracked.style_set_ref().is_tombstoned(id_5),
            "aliased StyleId 5 must be reclaimed"
        );
    }

    #[test]
    fn reclaim_styles_work_is_independent_of_scrollback_depth() {
        const LINES: usize = 24;
        const COLS: usize = 80;

        for scrollback in [0usize, 1_000usize, 20_000usize] {
            let mut grid = Grid::<Square>::new(LINES, COLS, scrollback);
            enable_tracking(&mut grid);
            let resyncs_before = grid.last_reclaim_stats.resync_count;
            for i in 0..scrollback {
                let id = intern_on_grid(&mut grid, rgb_style((i % 2000) + 1));
                write_styled_row(&mut grid, 0, id);
                grid.scroll_up(&(Line(0)..Line(LINES as i32)), 1);
            }
            // Style all visible rows as well.
            for r in 0..LINES as i32 {
                let id = intern_on_grid(&mut grid, rgb_style(5000 + r as usize));
                write_styled_row(&mut grid, r, id);
            }

            grid.reclaim_styles();
            assert!(
                grid.last_reclaim_stats.rows_visited <= LINES,
                "scrollback={scrollback}: rows_visited={} exceeded screen_lines={LINES}",
                grid.last_reclaim_stats.rows_visited
            );
            assert!(
                grid.last_reclaim_stats.cells_visited <= LINES * COLS,
                "scrollback={scrollback}: cells_visited={} exceeded {}",
                grid.last_reclaim_stats.cells_visited,
                LINES * COLS
            );
            assert_eq!(grid.last_reclaim_stats.resync_count, resyncs_before);
        }
    }

    #[test]
    fn light_colour_rows_below_high_water_visit_zero_cells_and_never_sweep() {
        // Default production thresholds (SWEEP_HIGH_WATER = 32,768): 5 styles
        // scrolled across a full 1,000-line scrollback must visit 0 boundary cells
        // and never run a recount or sweep.
        let mut grid = Grid::<Square>::new(24, 80, 1_000);
        let ids: Vec<StyleId> = (1..=5)
            .map(|i| intern_on_grid(&mut grid, rgb_style(i)))
            .collect();
        for i in 0..3_000usize {
            let id = ids[i % ids.len()];
            grid[Line(0)][Column(0)] = Square::from_char('w').with_style_id(id);
            grid[Line(0)][Column(1)] = Square::from_char('o').with_style_id(id);
            grid[Line(0)].has_styles = true;
            grid.scroll_up(&(Line(0)..Line(24)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, 0,
            "below SWEEP_HIGH_WATER, boundary hooks must visit 0 cells"
        );
        assert_eq!(grid.last_reclaim_stats.rows_visited, 0);
        assert_eq!(grid.last_reclaim_stats.cells_visited, 0);
        assert_eq!(grid.last_reclaim_stats.sweep_count, 0);
        assert_eq!(grid.last_reclaim_stats.resync_count, 0);
    }

    #[test]
    fn crossing_high_water_runs_one_full_recount_then_incremental_sweeps() {
        // Production thresholds: stay untracked below 32,768, perform exactly one
        // full recount at the first sweep after crossing 32,768, then run
        // incremental sweeps (rows_visited <= screen_lines) matching the oracle.
        const LINES: usize = 24;
        const COLS: usize = 80;
        let mut grid = Grid::<Square>::new(LINES, COLS, 1_000);
        let mut next_id = 1usize;

        // Intern 32,000 styles (< 32,768) across 400 scrolled rows: 0 boundary work.
        for _ in 0..400 {
            for col in 0..COLS {
                let id = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
                grid[Line(0)][Column(col)] = Square::from_char('a').with_style_id(id);
            }
            grid[Line(0)].has_styles = true;
            grid.scroll_up(&(Line(0)..Line(LINES as i32)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, 0,
            "must visit 0 boundary cells before crossing SWEEP_HIGH_WATER"
        );
        assert_eq!(grid.last_reclaim_stats.sweep_count, 0);
        assert_eq!(grid.last_reclaim_stats.resync_count, 0);

        // Push past SWEEP_HIGH_WATER (32,768) until the first automatic sweep runs.
        while grid.last_reclaim_stats.sweep_count == 0 {
            for col in 0..COLS {
                let id = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
                grid[Line(0)][Column(col)] = Square::from_char('b').with_style_id(id);
            }
            grid[Line(0)].has_styles = true;
            grid.scroll_up(&(Line(0)..Line(LINES as i32)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.resync_count, 1,
            "first sweep after crossing high water must perform exactly one full recount"
        );
        assert!(!grid.styles_need_resync(), "tracking must now be active");
        assert_non_visible_oracle(&grid);

        // Scroll more styled rows and run a second sweep: must be incremental.
        for _ in 0..50 {
            let id = intern_on_grid(&mut grid, rgb_style(next_id));
            next_id += 1;
            write_styled_row(&mut grid, 0, id);
            grid.scroll_up(&(Line(0)..Line(LINES as i32)), 1);
        }
        grid.reclaim_styles();
        assert_eq!(
            grid.last_reclaim_stats.resync_count, 1,
            "subsequent sweep while above low water must stay incremental (no second recount)"
        );
        assert!(
            grid.last_reclaim_stats.rows_visited <= LINES,
            "rows_visited={} exceeded screen_lines={LINES}",
            grid.last_reclaim_stats.rows_visited
        );
        assert!(grid.last_reclaim_stats.cells_visited <= LINES * COLS);
        assert_non_visible_oracle(&grid);
    }

    #[test]
    fn dropping_below_high_water_and_scrolling_stops_tracking_via_cutoff() {
        let mut grid = Grid::<Square>::new(6, 10, 50);
        grid.set_sweep_high_water_for_test(64);
        let mut next_id = 1usize;

        // 1) Below high_water (64): untracked, 0 boundary cells visited.
        for _ in 0..5 {
            for col in 0..10 {
                let id = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
                grid[Line(0)][Column(col)] = Square::from_char('a').with_style_id(id);
            }
            grid[Line(0)].has_styles = true;
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert_eq!(grid.last_reclaim_stats.boundary_cells_visited, 0);

        // 2) Cross high_water (64) and reclaim -> first full recount turns tracking ON.
        for _ in 0..25 {
            let _ = intern_on_grid(&mut grid, rgb_style(next_id));
            next_id += 1;
        }
        intern_on_grid(&mut grid, Style::default());
        grid.reclaim_styles();
        assert_eq!(grid.last_reclaim_stats.resync_count, 1);
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);

        // 3) Oscillate around high_water (64) with frequent sweeps: no flapping.
        for _ in 0..10 {
            for _ in 0..20 {
                let _ = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
            }
            intern_on_grid(&mut grid, Style::default());
            grid.reclaim_styles();
            assert!(!grid.styles_need_resync());
            assert_non_visible_oracle(&grid);
        }
        assert_eq!(
            grid.last_reclaim_stats.resync_count, 1,
            "oscillating around high_water must not flap resyncs"
        );

        // 4) Clear history and visible rows -> styles_need_resync = true; even
        // after a reclaim, scrolling with 1 style hits the cutoff and stops tracking.
        grid.clear_history();
        grid.reset_region(..);
        grid.reclaim_styles();
        let s_small = intern_on_grid(&mut grid, rgb_style(next_id));
        next_id += 1;
        for _ in 0..200 {
            write_styled_row(&mut grid, 0, s_small);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(
            grid.styles_need_resync(),
            "scrolling without sweeps must trip cutoff and stop tracking"
        );
        let visits_at_stop = grid.last_reclaim_stats.boundary_cells_visited;
        for _ in 0..50 {
            write_styled_row(&mut grid, 0, s_small);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, visits_at_stop,
            "after cutoff stops tracking, boundary hooks must visit 0 more cells"
        );

        // 5) Grow back past high_water (64): slow post-cutoff sweep stays untracked,
        // then a frequent sweep (7 scrolled rows, 2 * 7 <= 50) restarts tracking.
        grid.reclaim_styles();
        assert!(
            grid.styles_need_resync(),
            "slow post-cutoff sweep must stay untracked"
        );
        for _ in 0..7 {
            for col in 0..10 {
                let id = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
                grid[Line(0)][Column(col)] = Square::from_char('c').with_style_id(id);
            }
            grid[Line(0)].has_styles = true;
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        let resyncs_before_restart = grid.last_reclaim_stats.resync_count;
        grid.reclaim_styles();
        assert_eq!(
            grid.last_reclaim_stats.resync_count,
            resyncs_before_restart + 1
        );
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);
    }

    #[test]
    fn stable_large_table_hits_cutoff_and_stops_tracking_without_sweeps() {
        // Test 1 (kills c1): stable large table, no novel interns, 2,000 scrolled
        // styled rows across a 20-line scrollback (10 cols -> recount budget = 200 cells).
        // Boundary hooks must stop once budget is reached, with zero sweeps.
        let mut grid = Grid::<Square>::new(6, 10, 20);
        grid.set_sweep_high_water_for_test(64);

        let mut ids = Vec::with_capacity(80);
        for i in 1..=80 {
            ids.push(intern_on_grid(&mut grid, rgb_style(i)));
        }
        for i in 0..20 {
            write_styled_row(&mut grid, 0, ids[i]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);

        let visits_before = grid.last_reclaim_stats.boundary_cells_visited;
        let sweeps_before = grid.last_reclaim_stats.sweep_count;
        let budget = 20 * 10;

        for i in 0..2_000usize {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }

        let visits_delta = grid.last_reclaim_stats.boundary_cells_visited - visits_before;
        assert_eq!(
            grid.last_reclaim_stats.sweep_count, sweeps_before,
            "no sweep should run when no novel interns arrive"
        );
        assert!(
            grid.styles_need_resync(),
            "cutoff must trip and set styles_need_resync = true"
        );
        assert!(
            visits_delta <= budget,
            "hook work {visits_delta} exceeded recount budget {budget}"
        );
    }

    #[test]
    fn saturation_after_cutoff_recovers_via_full_recount_and_matches_oracle() {
        // Test 2: after cutoff stops tracking, later saturation still recovers
        // through a full recount and restores exact oracle counts.
        let mut grid = Grid::<Square>::new(6, 100, 700);
        grid.set_sweep_high_water_for_test(64);

        let mut ids = Vec::with_capacity(80);
        for i in 1..=80 {
            ids.push(intern_on_grid(&mut grid, rgb_style(i)));
        }
        for i in 0..700 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        // Scroll 800 styled rows (> 700 history_size budget).
        for i in 0..800 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(grid.styles_need_resync(), "cutoff must have fired");

        // Now fill scrollback with distinct styles until the table saturates at u16::MAX.
        let mut next_id = 81usize;
        while !grid.style_set_ref().is_saturated() {
            for col in 0..100 {
                let id = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
                grid[Line(0)][Column(col)] = Square::from_char('s').with_style_id(id);
                if grid.style_set_ref().is_saturated() {
                    break;
                }
            }
            grid[Line(0)].has_styles = true;
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(grid.style_set_ref().is_saturated());
        grid.reset_region(..);
        grid.clear_history();
        assert!(grid.styles_need_resync());

        let resyncs_before = grid.last_reclaim_stats.resync_count;
        let fresh_style = rgb_style(999_999);
        let fresh_id = intern_on_grid(&mut grid, fresh_style);
        assert_ne!(fresh_id, DEFAULT_STYLE_ID);
        assert_eq!(grid.style_set_ref().get(fresh_id), fresh_style);
        assert!(
            grid.last_reclaim_stats.resync_count > resyncs_before,
            "saturation recovery after cutoff must run a full recount"
        );
        assert!(!grid.styles_need_resync());
        assert_non_visible_oracle(&grid);
    }

    #[test]
    fn frequent_sweeps_reset_cutoff_budget_and_stay_incremental() {
        // Test 3 (kills c2 and c3): when sweeps happen frequently (each interval
        // visits fewer boundary cells than the recount budget), the cutoff must
        // NEVER fire even though cumulative visits across all intervals far exceed
        // the budget.
        let mut grid = Grid::<Square>::new(6, 10, 50);
        grid.set_sweep_high_water_for_test(64);

        let mut next_id = 1usize;
        for _ in 0..50 {
            let id = intern_on_grid(&mut grid, rgb_style(next_id));
            next_id += 1;
            write_styled_row(&mut grid, 0, id);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        for _ in 0..30 {
            let _ = intern_on_grid(&mut grid, rgb_style(next_id));
            next_id += 1;
        }
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());
        let resyncs_after_init = grid.last_reclaim_stats.resync_count;
        assert_eq!(resyncs_after_init, 1);

        // Budget is 50 * 10 = 500 cells. Run 30 rounds x 10 scrolled styled rows
        // (each round visits 20 * 10 = 200 cells < 500, total 6,000 cells >> 500).
        for _ in 0..30 {
            for _ in 0..10 {
                let id = intern_on_grid(&mut grid, rgb_style(next_id));
                next_id += 1;
                write_styled_row(&mut grid, 0, id);
                grid.scroll_up(&(Line(0)..Line(6)), 1);
            }
            grid.reclaim_styles();
            assert!(
                !grid.styles_need_resync(),
                "frequent sweeps must reset cutoff counter and stay incremental"
            );
            assert_eq!(grid.last_reclaim_stats.resync_count, resyncs_after_init);
            assert!(grid.last_reclaim_stats.rows_visited <= 6);
            assert_non_visible_oracle(&grid);
        }
    }

    #[test]
    fn cycling_large_table_stays_untracked_after_cutoff_until_frequent_or_saturated() {
        // Point 4 (bench-mid state machine): once the bounded-cost cutoff trips
        // on a slow-sweep non-saturated workload, a subsequent full-recount sweep
        // with `2 * evicted_since_last > history_size.max(screen_lines)` leaves
        // tracking OFF (zero hook work on the next interval). Tracking re-enables
        // when sweeps become frequent (`2 * evicted_since_last <= budget_rows`)
        // or when saturated.
        let mut grid = Grid::<Square>::new(6, 10, 40);
        grid.set_sweep_high_water_for_test(64);

        let mut ids = Vec::with_capacity(40);
        for i in 1..=40 {
            ids.push(intern_on_grid(&mut grid, rgb_style(i)));
        }
        // Fill 40-row scrollback so all 40 IDs stay live, and activate tracking.
        for &id in &ids {
            write_styled_row(&mut grid, 0, id);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        grid.reclaim_styles();
        assert!(!grid.styles_need_resync());

        // Interval 1 (slow): scroll 60 styled rows (> 40/2 = 20 -> trips cutoff,
        // evicted_since_last = 60, 2 * 60 = 120 > 40).
        for i in 0..60 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(grid.styles_need_resync(), "cutoff must have tripped");

        // Full recount at end of slow non-saturated interval must leave tracking OFF.
        grid.reclaim_styles();
        assert!(
            grid.styles_need_resync(),
            "non-saturated sweep after cutoff with slow eviction cadence must stay untracked"
        );

        // Interval 2 (slow): 60 more scrolled styled rows must visit ZERO boundary cells.
        let visits_before = grid.last_reclaim_stats.boundary_cells_visited;
        for i in 0..60 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, visits_before,
            "untracked slow-sweep interval must visit 0 boundary cells"
        );
        grid.reclaim_styles();
        assert!(
            grid.styles_need_resync(),
            "still slow (evicted=60) -> must still stay untracked"
        );

        // Interval 3 (frequent): only 5 evicted rows (2 * 5 = 10 <= 40) -> re-enables tracking!
        for i in 0..5 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        grid.reclaim_styles();
        assert!(
            !grid.styles_need_resync(),
            "frequent sweep interval must re-enable incremental tracking"
        );
        assert_non_visible_oracle(&grid);

        // F9 (kills p4g): after returning to Tracking, scroll 30 UNSTYLED rows
        // (evicted_since_last = 30 -> 2 * 30 = 60 > 40, but 0 styled boundary
        // cells visited so cutoff does NOT trip), trigger a non-cutoff resync
        // via resize, reclaim, and assert tracking stays enabled.
        let visits_before_unstyled = grid.last_reclaim_stats.boundary_cells_visited;
        for _ in 0..30 {
            for col in 0..10 {
                grid[Line(0)][Column(col)] = Square::from_char('u');
            }
            grid[Line(0)].has_styles = false;
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert_eq!(
            grid.last_reclaim_stats.boundary_cells_visited, visits_before_unstyled,
            "unstyled rows must not spend cutoff budget"
        );
        assert!(!grid.styles_need_resync(), "cutoff must not have tripped");
        grid.resize(false, 6, 10);
        assert!(
            grid.styles_need_resync(),
            "resize requests a non-cutoff resync"
        );
        grid.reclaim_styles();
        assert!(
            !grid.styles_need_resync(),
            "non-cutoff resync after returning to Tracking must not leak stale cutoff_tripped"
        );
        assert_non_visible_oracle(&grid);

        // N4: clear_history and initialize_all clear cutoff_tripped so a purged
        // session starts clean on its next sweep, whereas resize during
        // UntrackedAfterCutoff preserves cutoff_tripped.
        for i in 0..60 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(grid.styles_need_resync(), "cutoff must have tripped");
        // Resize during UntrackedAfterCutoff must NOT clear cutoff_tripped:
        grid.resize(false, 6, 10);
        grid.reclaim_styles();
        assert!(
            grid.styles_need_resync(),
            "resize during UntrackedAfterCutoff must preserve cutoff_tripped"
        );
        // clear_history DOES clear cutoff_tripped:
        grid.clear_history();
        grid.reclaim_styles();
        assert!(
            !grid.styles_need_resync(),
            "clear_history must clear cutoff_tripped so a purged session starts clean"
        );
        // initialize_all ALSO clears cutoff_tripped:
        for i in 0..40 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        grid.reclaim_styles();
        for i in 0..60 {
            write_styled_row(&mut grid, 0, ids[i % ids.len()]);
            grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(grid.styles_need_resync());
        grid.initialize_all();
        grid.reclaim_styles();
        assert!(
            !grid.styles_need_resync(),
            "initialize_all must clear cutoff_tripped so a reinitialized grid starts clean"
        );

        // Interval 4 (kills p4b): trip cutoff again with slow evictions, then
        // saturate the table (filling distinct styles without triggering an
        // intervening sweep by keeping SWEEP_HIGH_WATER = 32_768 until saturated)
        // and verify that saturation re-enables tracking even when
        // `2 * evicted_since_last > budget_rows`.
        let mut sat_grid = Grid::<Square>::new(6, 100, 700);
        sat_grid.set_sweep_high_water_for_test(64);
        let s_ids: Vec<StyleId> = (1..=80)
            .map(|i| intern_on_grid(&mut sat_grid, rgb_style(i)))
            .collect();
        for i in 0..700 {
            write_styled_row(&mut sat_grid, 0, s_ids[i % s_ids.len()]);
            sat_grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        sat_grid.reclaim_styles();
        assert!(!sat_grid.styles_need_resync());
        // Trip cutoff with 800 scrolled rows (evicted > 700/2).
        for i in 0..800 {
            write_styled_row(&mut sat_grid, 0, s_ids[i % s_ids.len()]);
            sat_grid.scroll_up(&(Line(0)..Line(6)), 1);
        }
        assert!(sat_grid.styles_need_resync());
        // Raise high_water above u16::MAX so we can saturate directly without
        // clearing cutoff_tripped via an intermediate sweep, then restore it.
        sat_grid.set_sweep_high_water_for_test(usize::MAX);
        for i in 81..=(u16::MAX as usize) {
            let _ = intern_on_grid(&mut sat_grid, rgb_style(i));
        }
        assert!(sat_grid.style_set_ref().is_saturated());
        sat_grid.set_sweep_high_water_for_test(32_768);
        sat_grid.reclaim_styles();
        assert!(
            !sat_grid.styles_need_resync(),
            "saturation must re-enable tracking even after cutoff with slow evictions"
        );
        assert_non_visible_oracle(&sat_grid);
    }
}
