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

/// At 10,000 books the rows drawn cover the view and half a view beyond
/// each edge, whatever the offset, and the collection's extent counts every
/// book, so the end is reachable and the count needs no drawn items
/// (QLT-013, LIB-005).
#[test]
fn drawn_rows_stay_bounded_by_the_view_at_any_offset() {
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
        let pitch = layout.row_top(1) - layout.row_top(0);
        let limit = (viewport * 2. / pitch).ceil() as usize + 2;
        let end = layout.extent(count) - viewport;
        for offset in [px(0.), px(12_345.), end, px(4_000.), px(0.)] {
            let drawn = layout.drawn(count, offset, viewport);
            assert!(drawn.len() <= limit, "{} rows at {offset:?}", drawn.len());
            // Every row in view is drawn.
            assert!(layout.row_top(drawn.start) <= offset.max(layout.top));
            assert!(
                drawn.end == rows || layout.row_top(drawn.end) >= offset + viewport,
                "{drawn:?} at {offset:?}"
            );
        }
        assert_eq!(layout.drawn(count, end, viewport).end, rows);
        assert_eq!(layout.max_offset(count, viewport), end);
        assert_eq!(layout.max_offset(1, viewport), px(0.));
        assert_eq!(
            layout.extent(count),
            layout.row_top(rows) - layout.gap.height + layout.bottom
        );
    }
    assert_eq!(grid(CardSize::Medium, 600.).extent(0), px(0.));
}
