use domain::preferences::{BookView, CardSize};
use gpui::{Pixels, px};
use ui::layout::Density;

use super::Layout;

const REM: Pixels = px(16.);

fn grid(size: CardSize, width: f32) -> Layout {
    Layout::new(BookView::Grid, size, px(width), Density::Comfortable, REM)
}

/// Each card size fits as many columns as the width holds without a card
/// narrower than its size, and the row fills the width exactly; more width
/// adds columns rather than stretching cards (DLIB-008, LAY-014).
#[test]
fn grid_columns_follow_the_card_size_and_the_width() {
    for (size, min, widths) in [
        (CardSize::Small, 120., [(604., 4), (1000., 7), (100., 1)]),
        (CardSize::Medium, 150., [(604., 3), (1000., 6), (100., 1)]),
        (CardSize::Large, 190., [(604., 2), (1000., 4), (100., 1)]),
    ] {
        for (width, columns) in widths {
            let layout = grid(size, width);
            assert_eq!(layout.columns, columns, "{size:?} at {width}");
            assert!(layout.item.width >= px(min), "{size:?} at {width}");
            if layout.item.width > px(min) {
                assert!((layout.span() - px(width)).abs() < px(0.01));
            }
            // Covers keep their 2:3 portrait over the copy block.
            assert_eq!(layout.item.height, layout.item.width * 1.5 + px(78.));
        }
    }
    let list = Layout::new(
        BookView::List,
        CardSize::Large,
        px(604.),
        Density::Comfortable,
        REM,
    );
    assert_eq!((list.columns, list.item.width), (1, px(604.)));
}

/// Large grid and list collections must cover the actual viewport, including
/// their end, without building a number of rows proportional to the archive.
/// The amount of justified overscan is intentionally not fixed (QLT-013).
#[test]
fn drawn_rows_cover_the_view_and_stay_bounded_as_the_collection_grows() {
    let count = 10_000;
    let viewport = px(600.);
    for layout in [
        grid(CardSize::Small, 1400.),
        Layout::new(
            BookView::List,
            CardSize::Medium,
            px(1000.),
            Density::Compact,
            REM,
        ),
    ] {
        let rows = layout.rows(count);
        let end = layout.max_offset(count, viewport);
        for offset in [px(0.), px(12_345.), end, px(4_000.), px(0.)] {
            let drawn = layout.drawn(count, offset, viewport);
            assert!(drawn.start <= drawn.end && drawn.end <= rows);
            // Independently intersect row geometry with the viewport. This
            // detects blanks without reproducing the row-indexing algorithm.
            let visible: Vec<_> = (0..rows)
                .filter(|&row| {
                    let top = layout.row_top(row);
                    top < offset + viewport && top + layout.item.height > offset
                })
                .collect();
            assert!(!visible.is_empty());
            assert!(
                visible.iter().all(|row| drawn.contains(row)),
                "missing visible row at {offset:?}"
            );
            // A deliberately generous relative bound catches whole-archive
            // rendering without specifying one particular overscan policy.
            assert!(
                drawn.len() <= visible.len() * 4 + 4,
                "excessive offscreen rows at {offset:?}"
            );
            if offset != end {
                let larger = layout.drawn(count * 10, offset, viewport);
                assert!(visible.iter().all(|row| larger.contains(row)));
                assert!(
                    larger.len() <= visible.len() * 4 + 4,
                    "growing the archive increased offscreen work beyond the viewport bound"
                );
            }
        }
        let last = layout.row_top(rows - 1);
        assert!(last < end + viewport && last + layout.item.height <= end + viewport);
        assert!(layout.drawn(count, end, viewport).contains(&(rows - 1)));
        assert_eq!(layout.max_offset(1, viewport), px(0.));
    }
    assert_eq!(grid(CardSize::Medium, 600.).extent(0), px(0.));
}
