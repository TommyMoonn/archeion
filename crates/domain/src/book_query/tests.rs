use std::time::Instant;

use super::*;
use crate::reading_records::BookProgress;

fn id(n: usize) -> BookId {
    BookId::try_from(format!("book-{n:032x}")).unwrap()
}

/// A present book at `path` with `title` and `author`.
fn book(n: usize, path: &str, title: Option<&str>, author: Option<&str>) -> BookRecord {
    BookRecord {
        id: id(n),
        path: PathBuf::from(path),
        presence: Presence::Available,
        metadata: SourceMetadata {
            title: title.map(str::to_owned),
            author: author.map(str::to_owned),
            ..SourceMetadata::default()
        },
        added_at_ms: 0,
        source: None,
        facts: BookFacts::default(),
    }
}

fn query(text: &str) -> BookQuery {
    BookQuery {
        collection: Collection::Library,
        text: text.to_owned(),
        filters: BookFilters::default(),
        sort: BookSort::Title,
    }
}

/// The titles a query returns, in order.
fn titles(index: &BookIndex, query: &BookQuery) -> Vec<String> {
    let result = index.query(query);
    result
        .books
        .iter()
        .map(|&at| index.books()[at].title.clone())
        .collect()
}

#[test]
fn added_dates_use_the_local_calendar_and_reject_out_of_range_times() {
    // 1971-07-01 12:00 UTC is the same date in every time zone's year.
    let date = super::local_date(46_872_000_000).unwrap();
    assert!(date.contains("71"), "{date}");
    assert_eq!(super::local_date(u64::MAX), None);
}

#[test]
fn folding_ignores_case_accents_punctuation_and_width() {
    for (text, folded) in [
        ("  Les Misérables ", "les miserables"),
        ("Don’t Panic", "dont panic"),
        ("e-Book: The  Guide!", "e book the guide"),
        ("ＡＢＣ　１２３", "abc 123"),
        ("Ærø ﬁsh", "ærø fish"),
        ("Ẓ̌a^b`c", "zabc"),
        ("東京 物語", "東京 物語"),
        ("…", ""),
    ] {
        assert_eq!(text::normalize(text), folded, "{text:?}");
    }
}

/// Every term must match some field, in any order and across fields; a
/// blank query is no search (LIB-007).
#[test]
fn search_matches_every_term_in_any_field() {
    let index = BookIndex::new([
        book(
            1,
            "Tolkien/hobbit.epub",
            Some("The Hobbit"),
            Some("J. R. R. Tolkien"),
        ),
        book(
            2,
            "misc/les-mis.epub",
            Some("Les Misérables"),
            Some("Victor Hugo"),
        ),
        book(3, "misc/ebook.epub", Some("An E-Book Primer"), None),
        book(4, "misc/dont.epub", Some("Don't Look Back"), Some("Anon")),
    ]);
    for (text, expected) in [
        ("hobbit tolkien", vec!["The Hobbit"]),
        ("TOLKIEN the", vec!["The Hobbit"]),
        ("miserables", vec!["Les Misérables"]),
        ("hugo les", vec!["Les Misérables"]),
        ("ebook", vec!["An E-Book Primer"]),
        ("e book", vec!["An E-Book Primer"]),
        ("dont", vec!["Don't Look Back"]),
        // A folder name and a file name match too.
        ("misc les", vec!["Les Misérables"]),
        ("hobbit.epub", vec!["The Hobbit"]),
        ("hobbit dragon", vec![]),
    ] {
        assert_eq!(titles(&index, &query(text)), expected, "{text:?}");
    }
    for blank in ["", "   ", "--"] {
        assert_eq!(titles(&index, &query(blank)).len(), 4, "{blank:?}");
    }
}

/// A title match ranks above an incidental folder or path match; equal
/// relevance follows the sort.
#[test]
fn relevance_prefers_titles_and_the_sort_orders_ties() {
    let index = BookIndex::new([
        book(1, "Dune/notes.epub", Some("Field Notes"), Some("Someone")),
        book(2, "a.epub", Some("Children of Dune"), Some("Frank Herbert")),
        book(3, "b.epub", Some("Dune"), Some("Frank Herbert")),
        book(5, "d.epub", Some("Dune"), Some("Another Author")),
    ]);
    assert_eq!(
        titles(&index, &query("dune")),
        ["Dune", "Dune", "Children of Dune", "Field Notes"]
    );
    // The two exact titles tie and keep the Title sort: author next.
    let result = index.query(&query("dune"));
    assert_eq!(
        index.books()[result.books[0]].author.as_deref(),
        Some("Another Author")
    );
}

/// Identifiers are searched only once the query has four characters
/// besides spaces.
#[test]
fn identifiers_need_a_four_character_query() {
    let mut isbn = book(1, "a.epub", Some("Alpha"), Some("Author"));
    isbn.metadata.identifier = Some("urn:isbn:9780261102217".to_owned());
    let index = BookIndex::new([isbn]);
    assert!(titles(&index, &query("978")).is_empty());
    assert_eq!(titles(&index, &query("9780")), ["Alpha"]);
    assert_eq!(titles(&index, &query("97 80")), ["Alpha"]);
}

/// Each sort is deterministic with equal keys and absent values, and
/// numbers in titles compare by value. Equal titles fall back to author,
/// then recency, then path (LIB-009).
#[test]
fn sorts_are_deterministic_with_equal_and_absent_keys() {
    let mut books = vec![
        book(1, "z/b10.epub", Some("Book 10"), Some("Émile")),
        book(2, "z/b2.epub", Some("book 2"), None),
        book(3, "y/same.epub", Some("Same"), Some("Bea")),
        book(4, "x/same.epub", Some("Same"), Some("Bea")),
        book(5, "untitled.epub", None, Some("adam")),
    ];
    books[0].facts.last_opened_at_ms = Some(20);
    books[2].facts.last_opened_at_ms = Some(30);
    books[0].added_at_ms = 5;
    books[1].added_at_ms = 9;
    books[4].added_at_ms = 9;
    let index = BookIndex::new(books);
    let order = |sort| {
        let mut query = query("");
        query.sort = sort;
        index
            .query(&query)
            .books
            .iter()
            .map(|&at| index.books()[at].path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        order(BookSort::Title),
        [
            "z/b2.epub",
            "z/b10.epub",
            "y/same.epub",
            "x/same.epub",
            "untitled.epub"
        ]
    );
    assert_eq!(
        order(BookSort::Author),
        [
            "untitled.epub",
            "y/same.epub",
            "x/same.epub",
            "z/b10.epub",
            "z/b2.epub"
        ]
    );
    assert_eq!(
        order(BookSort::RecentlyOpened),
        [
            "y/same.epub",
            "z/b10.epub",
            "z/b2.epub",
            "x/same.epub",
            "untitled.epub"
        ]
    );
    assert_eq!(
        order(BookSort::RecentlyAdded),
        [
            "z/b2.epub",
            "untitled.epub",
            "z/b10.epub",
            "x/same.epub",
            "y/same.epub"
        ]
    );
}

/// Recently added breaks a tie in time and title by the path as written,
/// as the reference does.
#[test]
fn recently_added_ties_follow_the_written_path() {
    let index = BookIndex::new([
        book(1, "a/y.epub", Some("Same"), None),
        book(2, "Z/x.epub", Some("Same"), None),
    ]);
    let mut added = query("");
    added.sort = BookSort::RecentlyAdded;
    let paths: Vec<_> = index
        .query(&added)
        .books
        .iter()
        .map(|&at| index.books()[at].path.clone())
        .collect();
    assert_eq!(
        paths,
        [PathBuf::from("Z/x.epub"), PathBuf::from("a/y.epub")]
    );
    // Title sort collates the path instead.
    let paths: Vec<_> = index
        .query(&query(""))
        .books
        .iter()
        .map(|&at| index.books()[at].path.clone())
        .collect();
    assert_eq!(
        paths,
        [PathBuf::from("a/y.epub"), PathBuf::from("Z/x.epub")]
    );
}

/// Values within a category match any; categories combine; options and
/// pruning use the archive's values (LIB-008).
#[test]
fn filters_combine_and_options_come_from_the_archive() {
    let mut books = vec![
        book(1, "a.epub", Some("A"), Some("X")),
        book(2, "b.epub", Some("B"), Some("X")),
        book(3, "c.epub", Some("C"), None),
        book(4, "d.epub", Some("D"), Some("X")),
    ];
    books[0].metadata.language = Some("en".to_owned());
    books[0].metadata.series = Some("The  Expanse".to_owned());
    books[0].metadata.subjects = vec!["Fiction".to_owned(), "Space".to_owned()];
    books[1].metadata.language = Some("EN ".to_owned());
    books[1].metadata.subjects = vec!["fiction".to_owned()];
    books[1].facts.favorite = true;
    books[1].facts.status = ReadingStatus::InProgress(BookProgress::try_from(500).unwrap());
    books[2].metadata.language = Some("fr".to_owned());
    books[2].facts.missing_cover = true;
    books[3].metadata.publisher = Some("Orbit".to_owned());
    books[3].facts.status = ReadingStatus::Completed;
    let index = BookIndex::new(books);
    let filtered = |filters: BookFilters| {
        let mut query = query("");
        query.filters = filters;
        titles(&index, &query)
    };
    let cases = [
        (
            BookFilters {
                languages: vec!["en".into()],
                ..Default::default()
            },
            vec!["A", "B"],
        ),
        (
            BookFilters {
                languages: vec!["en".into(), "FR".into()],
                ..Default::default()
            },
            vec!["A", "B", "C"],
        ),
        (
            BookFilters {
                languages: vec!["en".into()],
                favorites_only: true,
                ..Default::default()
            },
            vec!["B"],
        ),
        (
            BookFilters {
                subjects: vec!["FICTION".into()],
                ..Default::default()
            },
            vec!["A", "B"],
        ),
        (
            BookFilters {
                series: vec!["the expanse".into()],
                ..Default::default()
            },
            vec!["A"],
        ),
        (
            BookFilters {
                publishers: vec!["orbit".into()],
                ..Default::default()
            },
            vec!["D"],
        ),
        (
            BookFilters {
                statuses: vec![StatusFilter::InProgress, StatusFilter::Completed],
                ..Default::default()
            },
            vec!["B", "D"],
        ),
        (
            BookFilters {
                statuses: vec![StatusFilter::Unread],
                ..Default::default()
            },
            vec!["A", "C"],
        ),
        (
            BookFilters {
                missing_metadata: true,
                ..Default::default()
            },
            vec!["C"],
        ),
        (
            BookFilters {
                missing_cover: true,
                ..Default::default()
            },
            vec!["C"],
        ),
    ];
    for (filters, expected) in cases {
        assert!(filters.is_active());
        assert_eq!(filtered(filters.clone()), expected, "{filters:?}");
    }
    assert!(!BookFilters::default().is_active());

    let options = index.filter_options();
    assert_eq!(options.languages, ["en", "fr"]);
    assert_eq!(options.subjects, ["Fiction", "Space"]);
    assert_eq!(options.series, ["The  Expanse"]);
    assert_eq!(options.publishers, ["Orbit"]);
    let mut chosen = BookFilters {
        languages: vec!["EN".into(), "de".into()],
        series: vec!["the expanse".into()],
        favorites_only: true,
        ..Default::default()
    };
    assert!(chosen.retain_options(&options));
    assert_eq!(chosen.languages, ["EN"]);
    assert_eq!(chosen.series, ["the expanse"]);
    assert!(chosen.favorites_only);
    assert!(!chosen.retain_options(&options));
}

/// A title shown from the file's name is not source metadata.
#[test]
fn a_display_fallback_is_still_missing_metadata() {
    let index = BookIndex::new([
        book(1, "Shelf/untitled.epub", None, Some("Author")),
        book(2, "named.epub", Some("Named"), Some("Author")),
    ]);
    assert_eq!(index.books()[0].title, "untitled");
    let mut missing = query("");
    missing.filters.missing_metadata = true;
    assert_eq!(titles(&index, &missing), ["untitled"]);
    // The fallback title is still searchable.
    assert_eq!(titles(&index, &query("untitled")), ["untitled"]);
}

/// An empty collection, no filter matches and no search matches are
/// distinct outcomes, and the count is the result's length (LIB-005,
/// LIB-010).
#[test]
fn empty_results_say_why() {
    let empty = BookIndex::new([]);
    assert_eq!(empty.query(&query("")).outcome, Outcome::Empty);
    assert_eq!(empty.query(&query("anything")).outcome, Outcome::Empty);

    let mut books = vec![book(1, "a.epub", Some("Alpha"), Some("X"))];
    books.push(book(2, "b.epub", Some("Beta"), Some("Y")));
    let index = BookIndex::new(books);
    let mut favorites = query("");
    favorites.collection = Collection::Favorites;
    assert_eq!(index.query(&favorites).outcome, Outcome::Empty);

    let mut filtered = query("alpha");
    filtered.filters.favorites_only = true;
    assert_eq!(
        index.query(&filtered),
        QueryResult {
            books: vec![],
            outcome: Outcome::NoFilterMatches
        }
    );
    assert_eq!(
        index.query(&query("gamma")),
        QueryResult {
            books: vec![],
            outcome: Outcome::NoSearchMatches
        }
    );
    let found = index.query(&query("a"));
    assert_eq!(found.outcome, Outcome::Found);
    assert_eq!(found.books.len(), 2);
}

/// A lazy membership set must restrict collection and filter outcomes
/// without changing the prepared catalog's ordinary search results.
#[test]
fn resolved_favorites_scope_search_and_filters_on_the_same_catalog() {
    let index = BookIndex::new([
        book(1, "a.epub", Some("Alpha"), None),
        book(2, "b.epub", Some("Beta"), None),
    ]);
    let favorites = HashSet::from([id(2)]);
    let mut scoped = query("alpha");
    scoped.collection = Collection::Favorites;
    assert_eq!(
        index.query_with_favorites(&scoped, &favorites).outcome,
        Outcome::NoSearchMatches
    );
    scoped.text.clear();
    let result = index.query_with_favorites(&scoped, &favorites);
    assert_eq!(
        result
            .books
            .iter()
            .map(|&at| &index.books()[at].id)
            .collect::<Vec<_>>(),
        [&id(2)]
    );
    scoped.collection = Collection::Library;
    scoped.filters.favorites_only = true;
    assert_eq!(index.query_with_favorites(&scoped, &favorites), result);
    assert_eq!(titles(&index, &query("")), ["Alpha", "Beta"]);
    // A folder view keeps its own membership and uses the resolved
    // favorites rather than the catalog's stale favorite facts.
    let folder = Path::new("");
    assert_eq!(
        index.query_folder(folder, &scoped, Some(&favorites)),
        result
    );
    assert_eq!(
        index
            .query_folder(Path::new("elsewhere"), &scoped, Some(&favorites))
            .books,
        Vec::<usize>::new()
    );
}

/// Reference workload: the same fixture and query as the Tauri
/// `libraryPerformanceEvidence` measurement. Run with
/// `cargo test --locked -p domain --release measures_library_query_workloads -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; reports timings without enforcing them"]
fn measures_library_query_workloads() {
    fn samples(mut work: impl FnMut()) -> Vec<f64> {
        work();
        (0..5)
            .map(|_| {
                let start = Instant::now();
                work();
                start.elapsed().as_secs_f64() * 1000.
            })
            .collect()
    }
    fn summary(mut samples: Vec<f64>) -> String {
        samples.sort_by(f64::total_cmp);
        format!(
            "median {:.3} ms, range {:.3}–{:.3}, samples {:.3?}",
            samples[2], samples[0], samples[4], samples
        )
    }
    for count in [50, 500, 2_000, 10_000] {
        let records: Vec<BookRecord> = (0..count)
            .map(|n| {
                let title = format!("Book {n}");
                let author = format!("Author {}", n % 37);
                book(n, &format!("{title}.epub"), Some(&title), Some(&author))
            })
            .collect();
        let creation = samples(|| {
            BookIndex::new(records.clone());
        });
        let index = BookIndex::new(records.clone());
        let search = samples(|| {
            index.query(&query("Book 4"));
        });
        let sort = samples(|| {
            index.query(&query(""));
        });
        println!("{count} books: index {}", summary(creation));
        println!("{count} books: search \"Book 4\" {}", summary(search));
        println!("{count} books: unsearched Title sort {}", summary(sort));
    }
}

/// Persist a position through the authorized publication and verified point
/// boundary, rather than manufacturing a reading-record JSON.
fn save_continuation(
    records: &crate::reading_records::ReadingRecords,
    book: &IndexedBook,
    opened: u64,
    progress: u16,
) {
    use epub::location::{
        Address, Boundary, Endpoint, Location, RecoveryContext, TextProjection, VerifiedPoint,
    };
    let (mut publication, opening) = records.open_managed(book.id.as_str(), &book.path).unwrap();
    let chapter = "Archeion test publication.";
    let point = Location::new(
        book.id.as_str(),
        publication.source_revision().unwrap(),
        Address::Point(Endpoint {
            document: publication.spine_document(0).unwrap(),
            text_revision: TextProjection::from_blocks([chapter]).unwrap().revision(),
            boundary: Boundary::Text(9),
        }),
        RecoveryContext::default(),
    )
    .unwrap();
    let point = VerifiedPoint::verify(point, &mut publication, |_, _, _| {
        TextProjection::from_blocks([chapter])
    })
    .unwrap();
    let session = opening.ready(&point).unwrap();
    session.record_opened(opened).unwrap();
    session
        .accept_position(&point, Some(BookProgress::try_from(progress).unwrap()))
        .unwrap()
        .commit()
        .unwrap();
}

/// The preview is recent-first and bounded. Unread, manually completed
/// and measured-complete books cannot enter it.
#[test]
fn continuation_uses_durable_progress_and_recency() {
    use crate::reading_records::ReadingRecords;
    use std::{fs, sync::atomic::AtomicBool};
    let root = tempfile::tempdir().unwrap();
    let original = include_bytes!("../../tests/fixtures/original.epub");
    let index = BookIndex::new((0..9).map(|n| {
        let path = format!("{n}.epub");
        fs::write(root.path().join(&path), original).unwrap();
        book(n, &path, Some("Original"), None)
    }));
    let records = ReadingRecords::open(root.path()).unwrap();
    for (at, opened) in [
        (0, 1),
        (1, 6),
        (2, 5),
        (3, 4),
        (4, 3),
        (5, 2),
        (6, 9),
        (7, 8),
    ] {
        save_continuation(
            &records,
            &index.books()[at],
            opened,
            if at == 7 { 9950 } else { 3400 },
        );
    }
    records
        .set_manual_completion(index.books()[6].id.as_str(), true)
        .unwrap();
    let preview = index
        .continue_reading(root.path(), &AtomicBool::new(false))
        .unwrap();
    let paths: Vec<_> = preview
        .iter()
        .map(|entry| index.books()[entry.at].path.as_path())
        .collect();
    assert_eq!(
        paths,
        ["1.epub", "2.epub", "3.epub", "4.epub", "5.epub"].map(Path::new)
    );
    assert!(
        preview
            .iter()
            .all(|entry| entry.progress == BookProgress::try_from(3400).unwrap())
    );
}

/// A saved point cannot move to a different source revision or be assigned
/// to an ambiguous copy. Reconciliation, not filename similarity, owns IDs.
#[test]
fn continuation_excludes_missing_replaced_and_ambiguous_sources() {
    use crate::{book_catalog::BookCatalog, reading_records::ReadingRecords};
    use std::{fs, sync::atomic::AtomicBool};
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let original = include_bytes!("../../tests/fixtures/original.epub");
    for name in ["original.epub", "gone.epub"] {
        fs::write(path.join(name), original).unwrap();
    }
    let catalog = BookCatalog::open(path).unwrap();
    let reconcile = || {
        let generation = catalog.generation().unwrap();
        let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
        catalog.publish(generation, scan, 1).unwrap()
    };
    let index = BookIndex::of_snapshot(&reconcile(), |_| BookFacts::default());
    let records = ReadingRecords::open(path).unwrap();
    for book in index.books() {
        save_continuation(&records, book, 1, 3400);
    }
    assert_eq!(
        index
            .continue_reading(path, &AtomicBool::new(false))
            .unwrap()
            .len(),
        2
    );
    fs::write(
        path.join("original.epub"),
        include_bytes!("../../tests/fixtures/replacement.epub"),
    )
    .unwrap();
    fs::remove_file(path.join("gone.epub")).unwrap();
    // Even the old accepted snapshot may not claim the old points are usable.
    assert!(
        index
            .continue_reading(path, &AtomicBool::new(false))
            .unwrap()
            .is_empty()
    );
    for name in ["copy-a.epub", "copy-b.epub"] {
        fs::write(path.join(name), original).unwrap();
    }
    let index = BookIndex::of_snapshot(&reconcile(), |_| BookFacts::default());
    assert!(
        index
            .continue_reading(path, &AtomicBool::new(false))
            .unwrap()
            .is_empty()
    );
}

/// The overview uses real topology, direct catalog membership and one query
/// order. Nested books must not inflate a parent folder's count (FLD-001).
#[test]
fn folders_keep_empty_directories_and_search_and_sort_the_accepted_topology() {
    use crate::{book_catalog::BookCatalog, preferences::FolderSort};
    use std::{fs, sync::atomic::AtomicBool};

    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    for folder in ["Zeta", "Alpha/Éditions 2", "Alpha/Éditions 10", "Empty"] {
        fs::create_dir_all(path.join(folder)).unwrap();
    }
    let epub = include_bytes!("../../tests/fixtures/original.epub");
    for book in ["Zeta/a.epub", "Zeta/b.epub", "Alpha/Éditions 2/c.epub"] {
        fs::write(path.join(book), epub).unwrap();
    }
    let catalog = BookCatalog::open(path).unwrap();
    let generation = catalog.generation().unwrap();
    let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
    let snapshot = catalog.publish(generation, scan, 1).unwrap();
    let index = FolderIndex::of_snapshot(&snapshot);
    let paths = |text, sort| {
        index
            .query(text, sort)
            .into_iter()
            .map(|at| index.entries()[at].display_path.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        paths("", FolderSort::Name),
        [
            "Alpha",
            "Alpha/Éditions 2",
            "Alpha/Éditions 10",
            "Empty",
            "Zeta"
        ]
    );
    assert_eq!(
        paths("alpha EDITIONS", FolderSort::Path),
        ["Alpha/Éditions 2", "Alpha/Éditions 10"]
    );
    assert!(paths("not present", FolderSort::Name).is_empty());
    assert_eq!(
        paths("", FolderSort::MostBooks),
        [
            "Zeta",
            "Alpha/Éditions 2",
            "Alpha",
            "Alpha/Éditions 10",
            "Empty"
        ]
    );
    let count = |folder| {
        index
            .entries()
            .iter()
            .find(|entry| entry.display_path == folder)
            .unwrap()
            .book_count
    };
    assert_eq!(count("Alpha"), 0);
    assert_eq!(count("Empty"), 0);
    assert_eq!(count("Alpha/Éditions 2"), 1);
    assert_eq!(count("Zeta"), 2);
    // Detail queries are limited to immediate children and preserve the
    // overview's normalized search and ordering rules.
    let children = |parent: &str, text: &str, sort| {
        index
            .query_children(std::path::Path::new(parent), text, sort)
            .into_iter()
            .map(|at| index.entries()[at].display_path.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        children("", "", FolderSort::Name),
        ["Alpha", "Empty", "Zeta"]
    );
    assert_eq!(
        children("Alpha", "EDITIONS", FolderSort::MostBooks),
        ["Alpha/Éditions 2", "Alpha/Éditions 10"]
    );
    assert!(children("", "EDITIONS", FolderSort::Name).is_empty());
    assert!(children("Empty", "", FolderSort::Name).is_empty());
}

/// Series identity comes from metadata, not paths or a guessed volume number.
#[test]
fn series_overview_groups_metadata_and_sorts_reading_facts() {
    use crate::preferences::SeriesSort;
    let mut a = book(1, "one/a.epub", Some("A volume"), None);
    a.metadata.series = Some("Star Saga".into());
    a.metadata.volume = Some("Special".into());
    a.facts.status = ReadingStatus::Completed;
    a.facts.last_opened_at_ms = Some(20);
    let mut b = book(2, "two/b.epub", Some("B volume"), None);
    b.metadata.series = Some("ＳＴＡＲ　ＳＡＧＡ".into());
    b.metadata.volume = Some("Special".into());
    b.facts.status = ReadingStatus::InProgress(BookProgress::try_from(2500).unwrap());
    let mut c = book(3, "one/c.epub", Some("C volume"), None);
    c.metadata.series = Some("Moon Tales".into());
    c.facts.last_opened_at_ms = Some(30);
    let mut d = book(4, "one/d.epub", Some("D volume"), None);
    d.metadata.series = Some("Star-Saga".into());
    let index = BookIndex::new([a, b, c, d, book(5, "one/solo.epub", Some("Solo"), None)]);
    let series = SeriesIndex::new(&index, |book| Ok(book.facts)).unwrap();
    let order = |sort| {
        series
            .query("", sort)
            .into_iter()
            .map(|at| series.entries()[at].key.as_str())
            .collect::<Vec<_>>()
    };
    let title = order(SeriesSort::Title);
    assert_eq!(title.len(), 3);
    assert_eq!(title[0], "moon tales");
    assert_eq!(
        &order(SeriesSort::RecentlyOpened)[..2],
        &["moon tales", "star saga"]
    );
    assert_eq!(order(SeriesSort::MostVolumes)[0], "star saga");
    let positions = series.query("  ＳＴＡＲ  ＳＡＧＡ ", SeriesSort::Title);
    assert_eq!(positions.len(), 1);
    let group = &series.entries()[positions[0]];
    assert_eq!((group.volumes, group.completed, group.started), (2, 1, 1));
    assert_eq!(group.status_label(), "1 in progress · 1 complete");
    assert_eq!(group.latest_opened, Some(20));
    let members = group.query(&index, "");
    assert_eq!(members.books.len(), 2);
    assert!(
        members
            .books
            .iter()
            .all(|&at| index.books()[at].metadata.volume.as_deref() == Some("Special"))
    );
    assert!(series.query("not a series", SeriesSort::Title).is_empty());
}

/// Natural display order does not invent sequence numbers for text or missing labels.
#[test]
fn series_volume_order_and_advisory_hints() {
    let rows = [
        (1, Some("10"), "A tenth"),
        (2, Some("Vol. 02"), "Z second"),
        (3, Some("1.5"), "Fraction"),
        (4, Some("1"), "First"),
        (5, Some("Book 2.0"), "A second"),
        (6, Some("Special"), "Special 10"),
        (7, Some(" special "), "Special 2"),
        (8, None, "Unknown"),
        (9, Some("４"), "Fourth"),
    ];
    let index = BookIndex::new(rows.into_iter().map(|(n, label, title)| {
        let mut book = book(n, &format!("{n}.epub"), Some(title), None);
        book.metadata.series = Some("Saga".into());
        book.metadata.volume = label.map(str::to_owned);
        book
    }));
    let series = SeriesIndex::new(&index, |book| Ok(book.facts)).unwrap();
    let entry = &series.entries()[0];
    let order = entry
        .query(&index, "")
        .books
        .into_iter()
        .map(|at| index.books()[at].id.clone())
        .collect::<Vec<_>>();
    assert_eq!(order, [4, 3, 5, 2, 9, 1, 7, 6, 8].map(id));
    assert!(
        entry
            .repeated_hints
            .iter()
            .any(|hint| hint == "Volume 2 appears 2 times")
    );
    assert!(
        entry
            .repeated_hints
            .iter()
            .any(|hint| hint == "\"special\" appears 2 times")
    );
    assert!(
        entry
            .gap_hints
            .iter()
            .any(|hint| hint == "Volume 3 may be missing")
    );
    assert_eq!(entry.continuation, SeriesTarget::Eligible(id(4)));
    assert_eq!(
        entry.next_volume(&id(4), ReadingStatus::Completed),
        SeriesTarget::Eligible(id(3))
    );
    assert_eq!(
        entry.next_volume(&id(3), ReadingStatus::Completed),
        SeriesTarget::Ambiguous
    );
    assert_eq!(
        entry.next_volume(&id(2), ReadingStatus::Completed),
        SeriesTarget::Ambiguous
    );
    assert_eq!(
        entry.next_volume(&id(6), ReadingStatus::Completed),
        SeriesTarget::Ambiguous
    );
    assert_eq!(
        entry.next_volume(&id(4), ReadingStatus::Unread),
        SeriesTarget::NoTarget
    );
    assert_eq!(index.books()[1].metadata.volume.as_deref(), Some("Vol. 02"));
}

/// Continuation uses actual reading state and does not skip unavailable or ambiguous targets.
#[test]
fn series_volume_continuation_respects_reading_state_and_availability() {
    let started = ReadingStatus::InProgress(BookProgress::try_from(2500).unwrap());
    let make = |n, label: Option<&str>, status, presence, opened| {
        let mut book = book(n, &format!("{n}.epub"), Some("Volume"), None);
        book.metadata.series = Some("Saga".into());
        book.metadata.volume = label.map(str::to_owned);
        book.facts.status = status;
        book.facts.last_opened_at_ms = opened;
        book.presence = presence;
        book
    };
    let index = BookIndex::new([
        make(
            1,
            Some("1"),
            ReadingStatus::Unread,
            Presence::Available,
            Some(100),
        ),
        make(2, Some("2"), started, Presence::Available, Some(20)),
        make(3, Some("3"), started, Presence::Missing, Some(30)),
        make(
            4,
            Some("4"),
            ReadingStatus::Unread,
            Presence::Available,
            None,
        ),
    ]);
    let series = SeriesIndex::new(&index, |book| Ok(book.facts)).unwrap();
    let entry = &series.entries()[0];
    assert_eq!(entry.continuation, SeriesTarget::Unavailable);
    assert_eq!(
        entry.next_volume(&id(2), ReadingStatus::Completed),
        SeriesTarget::Unavailable
    );
    let series = SeriesIndex::new(&index, |book| {
        let mut facts = book.facts;
        if book.id == id(3) {
            facts.status = ReadingStatus::Unread;
        }
        Ok(facts)
    })
    .unwrap();
    assert_eq!(
        series.entries()[0].continuation,
        SeriesTarget::Eligible(id(2))
    );
    let index = BookIndex::new([
        make(
            1,
            Some("1"),
            ReadingStatus::Completed,
            Presence::Available,
            None,
        ),
        make(
            2,
            Some("Vol. 01"),
            ReadingStatus::Unread,
            Presence::Available,
            None,
        ),
        make(3, None, ReadingStatus::Unread, Presence::Available, None),
    ]);
    let series = SeriesIndex::new(&index, |book| Ok(book.facts)).unwrap();
    assert_eq!(series.entries()[0].continuation, SeriesTarget::Ambiguous);
}

/// A reading edit changes the series summary and next eligible book without
/// treating an unverifiable saved position as unread.
#[test]
fn reading_projection_refreshes_series_and_excludes_unverified_progress() {
    let mut a = book(1, "one.epub", Some("One"), None);
    a.metadata.series = Some("Series".into());
    a.metadata.volume = Some("1".into());
    let mut b = book(2, "two.epub", Some("Two"), None);
    b.metadata.series = Some("Series".into());
    b.metadata.volume = Some("2".into());
    let original = BookIndex::new([a.clone(), b.clone()]);
    let series = SeriesIndex::new(&original, |book| Ok(book.facts)).unwrap();
    assert_eq!(
        series.entries()[0].continuation,
        SeriesTarget::Eligible(id(1))
    );
    a.facts.status = ReadingStatus::Completed;
    let completed = BookIndex::new([a.clone(), b.clone()]);
    let changed = HashSet::from([id(1)]);
    let updated = series.refresh_reading(&completed, &changed);
    assert_eq!(updated.entries()[0].status_label(), "1 complete · 1 unread");
    assert_eq!(
        updated.entries()[0].continuation,
        SeriesTarget::Eligible(id(2))
    );
    a.facts.status = ReadingStatus::Unread;
    a.facts.status_known = false;
    let unverified = BookIndex::new([a, b]);
    let updated = updated.refresh_reading(&unverified, &changed);
    assert_eq!(
        updated.entries()[0].status_label(),
        "1 unread · 1 unavailable"
    );
    assert_eq!(updated.entries()[0].continuation, SeriesTarget::Unavailable);
    let mut unread = query("");
    unread.filters.statuses = vec![StatusFilter::Unread];
    assert_eq!(titles(&unverified, &unread), ["Two"]);
}
