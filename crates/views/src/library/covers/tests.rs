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

/// Only drawn books ask for covers, in the order they were drawn; a book
/// that cannot be read shows the fallback without a request (STATE-028).
#[test]
fn drawn_books_ask_for_their_covers_in_order() {
    let index = index(4);
    let books: Vec<_> = index.books().iter().collect();
    let mut covers = Covers::default();
    covers.begin_frame(Some(Path::new("A")));
    assert!(matches!(covers.show(books[2]), Shown::Pending));
    assert!(matches!(covers.show(books[0]), Shown::Pending));
    covers.end_frame();
    assert!(covers.idle_with_work());
    assert_eq!(
        read_all(&mut covers),
        [books[2].path.clone(), books[0].path.clone()]
    );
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

/// Visible covers start first, and a slow request does not serialize the
/// others. A new frame replaces queued work without duplicating active work.
#[test]
fn visible_covers_take_priority_and_workers_follow_the_latest_frame() {
    let index = index(20);
    let books: Vec<_> = index.books().iter().collect();
    let mut covers = Covers::default();
    covers.begin_frame(Some(Path::new("A")));
    for book in &books[..10] {
        covers.show(book);
    }
    covers.prioritize(books[3..8].iter().copied());
    covers.end_frame();
    let mut active: Vec<_> = (0..MAX_READS).map(|_| covers.next().unwrap()).collect();
    assert_eq!(
        active
            .iter()
            .map(|request| &request.key.path)
            .collect::<Vec<_>>(),
        books[3..3 + MAX_READS]
            .iter()
            .map(|book| &book.path)
            .collect::<Vec<_>>()
    );
    assert!(covers.next().is_none());
    frame(&mut covers, "A", &books[10..15]);
    assert!(!covers.idle_with_work());
    let request = active.remove(1);
    covers.finish(Loaded {
        generation: request.generation,
        key: request.key,
        image: None,
    });
    assert!(covers.idle_with_work());
    let new = covers.next().unwrap();
    assert_eq!(new.key.path, books[10].path);
    assert!(covers.next().is_none());
    for request in active.into_iter().chain([new]) {
        covers.finish(Loaded {
            generation: request.generation,
            key: request.key,
            image: None,
        });
    }
    assert_eq!(
        read_all(&mut covers),
        books[11..15]
            .iter()
            .map(|book| book.path.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn prefetched_completions_only_invalidate_when_the_cover_is_drawn() {
    let index = index(3);
    let books = index.books();
    let mut covers = Covers::default();
    covers.begin_frame(Some(Path::new("A")));
    covers.show(&books[0]);
    covers.prefetch(&books[1]);
    covers.prefetch(&books[2]);
    let visible = covers.next().unwrap();
    let near = covers.next().unwrap();
    let later = covers.next().unwrap();
    let loaded = |request: Request| Loaded {
        generation: request.generation,
        key: request.key,
        image: Some(Arc::new(ui::png_image(PIXEL).unwrap())),
    };
    assert!(covers.finish(loaded(visible)));
    assert!(!covers.finish(loaded(near)));
    covers.begin_frame(Some(Path::new("A")));
    assert!(matches!(covers.show(&books[1]), Shown::Image(_)));
    assert!(matches!(covers.show(&books[2]), Shown::Pending));
    assert!(covers.finish(loaded(later)));
}
