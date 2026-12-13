use std::path::Path;

use domain::{
    book_catalog::BookId,
    book_query::{BookFacts, BookIndex, BookRecord, Presence, SourceFile},
};
use epub::SourceMetadata;

use super::*;

/// A 1×1 PNG.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn record(n: usize) -> BookRecord {
    BookRecord {
        id: BookId::try_from(format!("book-{n:032x}")).unwrap(),
        path: format!("{n:05}.epub").into(),
        presence: Presence::Available,
        metadata: SourceMetadata::default(),
        added_at_ms: 0,
        source: Some(SourceFile {
            bytes: 1,
            modified: 1,
        }),
        facts: BookFacts::default(),
    }
}

fn index(count: usize) -> BookIndex {
    BookIndex::new((0..count).map(record))
}

/// Draws `books` in one frame of the archive at `root` and returns the
/// covers released.
fn frame(covers: &mut Covers, root: &str, books: &[&IndexedBook]) -> usize {
    let mut released = covers.begin_frame(Some(Path::new(root))).len();
    for book in books {
        covers.show(book);
    }
    released += covers.end_frame().len();
    released
}

/// Reads every wanted cover as the worker would, each arriving as an image.
fn read_all(covers: &mut Covers) -> Vec<PathBuf> {
    let image = Arc::new(ui::png_image(PIXEL).unwrap());
    let mut read = Vec::new();
    while let Some(request) = covers.next() {
        read.push(request.key.path.clone());
        covers.finish(Loaded {
            generation: request.generation,
            key: request.key,
            image: Some(Arc::clone(&image)),
        });
    }
    read
}

/// Drawn books ask for their covers; a book
/// that cannot be read shows the fallback without a request (STATE-028).
#[test]
fn drawn_books_request_covers_and_unreadable_books_use_the_fallback() {
    let index = index(4);
    let books: Vec<_> = index.books().iter().collect();
    let mut covers = Covers::default();
    covers.begin_frame(Some(Path::new("A")));
    assert!(matches!(covers.show(books[2]), Shown::Pending));
    assert!(matches!(covers.show(books[0]), Shown::Pending));
    covers.end_frame();
    assert!(covers.idle_with_work());
    let mut requested = read_all(&mut covers);
    requested.sort();
    assert_eq!(requested, [books[0].path.clone(), books[2].path.clone()]);
    assert!(!covers.idle_with_work());

    let unreadable = BookIndex::new([BookRecord {
        presence: Presence::Unreadable,
        ..record(9)
    }]);
    covers.begin_frame(Some(Path::new("A")));
    assert!(matches!(covers.show(books[2]), Shown::Image(_)));
    assert!(matches!(
        covers.show(&unreadable.books()[0]),
        Shown::Fallback
    ));
    covers.end_frame();
    assert!(!covers.idle_with_work());
}

/// Scrolling far through a large collection and back keeps the decoded
/// covers bounded by what is drawn, never by the collection's size, and a
/// fast pass leaves no queue of covers nobody sees (QLT-013).
#[test]
fn decoded_covers_stay_bounded_through_a_scroll_and_its_reversal() {
    let index = index(10_000);
    let books: Vec<_> = index.books().iter().collect();
    let mut covers = Covers::default();
    let view = 40;
    let mut max_resident = 0;
    let mut released = 0;
    for start in (0..books.len() - view)
        .step_by(view)
        .chain((0..2_000).rev().step_by(view))
    {
        released += frame(&mut covers, "A", &books[start..start + view]);
        read_all(&mut covers);
        max_resident = max_resident.max(covers.resident());
    }
    // What the last frames drew, plus the frame's own arrivals.
    assert!(
        max_resident <= MIN_RESIDENT.max(view * 2) + view,
        "{max_resident}"
    );
    assert!(released > 0);

    // A frame that moved on before its covers were read wants only its own.
    frame(&mut covers, "A", &books[5_000..5_000 + view]);
    frame(&mut covers, "A", &books[9_000..9_000 + view]);
    let read = read_all(&mut covers);
    assert_eq!(read.len(), view);
    assert!(
        read.iter()
            .all(|path| books[9_000..].iter().any(|book| book.path == *path))
    );
}

/// Another archive releases every cover, and a cover read for the previous
/// archive is dropped when it arrives.
#[test]
fn another_archive_releases_covers_and_drops_late_ones() {
    let index = index(3);
    let books: Vec<_> = index.books().iter().collect();
    let mut covers = Covers::default();
    frame(&mut covers, "A", &books[..2]);
    read_all(&mut covers);
    frame(&mut covers, "A", &books[2..]);
    let late = covers.next().unwrap();
    assert_eq!(frame(&mut covers, "B", &books[..1]), 2);
    covers.finish(Loaded {
        generation: late.generation,
        key: late.key,
        image: Some(Arc::new(ui::png_image(PIXEL).unwrap())),
    });
    assert_eq!(covers.resident(), 0);
    assert_eq!(read_all(&mut covers).len(), 1);
}

/// A slow optional cover cannot serialize visible work. The worker pool
/// remains bounded and never starts obsolete queued work after a scroll.
#[test]
fn visible_covers_take_priority_without_serializing_or_leaking_queued_work() {
    let index = index(MAX_READS * 4 + 4);
    let books = index.books();
    let mut covers = Covers::default();
    let root = Path::new("A");
    covers.begin_frame(Some(root));
    // Offscreen work was queued first, but both visible covers must be
    // eligible before it. Do not prescribe the order within that group.
    for book in &books[2..] {
        covers.prefetch(book);
    }
    for book in &books[..2] {
        assert!(matches!(covers.show(book), Shown::Pending));
    }
    covers.prioritize(books[..2].iter());
    covers.end_frame();
    let first = covers.next().expect("first visible cover");
    let second = covers
        .next()
        .expect("slow first cover must not block another");
    assert_ne!(first.key.path, second.key.path);
    assert!([&books[0].path, &books[1].path].contains(&&first.key.path));
    assert!([&books[0].path, &books[1].path].contains(&&second.key.path));
    let mut active = vec![first, second];
    while let Some(request) = covers.next() {
        assert!(active.iter().all(|previous| previous.key != request.key));
        active.push(request);
        assert!(active.len() <= MAX_READS, "unbounded concurrent cover work");
    }
    let new_book = books
        .iter()
        .find(|book| active.iter().all(|request| request.key.path != book.path))
        .expect("bounded workers must leave some covers queued");
    frame(&mut covers, "A", &[new_book]);
    let completed = active.pop().unwrap();
    covers.finish(Loaded {
        generation: completed.generation,
        key: completed.key,
        image: None,
    });
    let request = covers
        .next()
        .expect("latest viewport must receive freed worker capacity");
    assert_eq!(request.key.path, new_book.path);
    for request in active.into_iter().chain([request]) {
        covers.finish(Loaded {
            generation: request.generation,
            key: request.key,
            image: None,
        });
    }
    assert!(
        covers.next().is_none(),
        "obsolete queued covers survived the scroll"
    );
    assert!(matches!(covers.show(new_book), Shown::Fallback));
}

/// Offscreen work is retained but cannot trigger a visible update until its
/// book enters the viewport. Exercise the scheduler's completion boundary.
#[test]
fn prefetched_covers_are_reused_and_only_visible_completions_request_redraw() {
    let index = index(3);
    let books = index.books();
    let mut covers = Covers::default();
    covers.begin_frame(Some(Path::new("A")));
    covers.show(&books[0]);
    covers.prefetch(&books[1]);
    covers.end_frame();
    let first = covers.next().unwrap();
    let second = covers.next().unwrap();
    let (visible, near) = if first.key.path == books[0].path {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(visible.key.path, books[0].path);
    assert_eq!(near.key.path, books[1].path);
    let loaded = |request: Request| Loaded {
        generation: request.generation,
        key: request.key,
        image: Some(Arc::new(ui::png_image(PIXEL).unwrap())),
    };
    assert!(covers.finish(loaded(visible)));
    assert!(!covers.finish(loaded(near)));
    covers.prefetch(&books[2]);
    let later = covers.next().unwrap();
    assert_eq!(later.key.path, books[2].path);
    covers.begin_frame(Some(Path::new("A")));
    assert!(matches!(covers.show(&books[1]), Shown::Image(_)));
    assert!(matches!(covers.show(&books[2]), Shown::Pending));
    covers.end_frame();
    assert!(
        covers.next().is_none(),
        "prefetched or active cover was requested twice"
    );
    assert!(covers.finish(loaded(later)));
    assert!(matches!(covers.show(&books[2]), Shown::Image(_)));
}
