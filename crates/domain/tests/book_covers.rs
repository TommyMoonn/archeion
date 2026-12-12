#![cfg(windows)]

//! Cover thumbnails from real EPUBs, cached per book and source revision.

use std::{
    fs::{self, File},
    io::{Cursor, ErrorKind, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

use domain::{
    book_catalog::{BookCatalog, BookId, Reconciliation},
    book_covers::{COVER_HEIGHT, COVER_WIDTH, Cover, CoverResult},
};
use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
use tempfile::tempdir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// How the package declares its cover.
enum Declared<'a> {
    None,
    /// An EPUB 3 `cover-image` item with this media type and member bytes.
    Item(&'a str, Option<&'a [u8]>),
    /// An EPUB 2 `cover` meta element naming an image item.
    Meta(&'a [u8]),
}

fn epub(declared: Declared<'_>) -> Vec<u8> {
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let mut entry = |name: &str, bytes: &[u8]| {
        writer.start_file(name, stored).unwrap();
        writer.write_all(bytes).unwrap();
    };
    entry("mimetype", b"application/epub+zip");
    entry(
        "META-INF/container.xml",
        br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    let (meta, item, member) = match declared {
        Declared::None => (String::new(), String::new(), None),
        Declared::Item(media_type, member) => (
            String::new(),
            format!(
                r#"<item id="art" href="images/cover%20art" media-type="{media_type}" properties="cover-image"/>"#
            ),
            member,
        ),
        Declared::Meta(member) => (
            r#"<meta name="cover" content=" art "/>"#.to_owned(),
            r#"<item id="art" href="images/cover%20art" media-type="image/jpeg"/>"#.to_owned(),
            Some(member),
        ),
    };
    entry(
        "OEBPS/book.opf",
        format!(
            r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book">urn:cover</dc:identifier><dc:title>Covered</dc:title>{meta}</metadata><manifest><item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/>{item}</manifest><spine><itemref idref="chapter"/></spine></package>"#
        )
        .as_bytes(),
    );
    entry(
        "OEBPS/chapter.xhtml",
        br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter</title></head><body><p>Text.</p></body></html>"#,
    );
    if let Some(member) = member {
        entry("OEBPS/images/cover art", member);
    }
    writer.finish().unwrap().into_inner()
}

fn image(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let pixels = RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(pixels)
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

/// A valid 1 x 1 GIF on a `side` x `side` logical screen; it decodes to
/// screen-sized RGBA without encoding that many pixels.
fn gif_screen(side: u16) -> Vec<u8> {
    let mut gif = image(1, 1, ImageFormat::Gif);
    gif[6..8].copy_from_slice(&side.to_le_bytes());
    gif[8..10].copy_from_slice(&side.to_le_bytes());
    gif
}

fn png_size(png: &[u8]) -> (u32, u32) {
    let decoded = image::load_from_memory_with_format(png, ImageFormat::Png).unwrap();
    (decoded.width(), decoded.height())
}

struct Archive {
    _fixture: tempfile::TempDir,
    root: PathBuf,
    catalog: BookCatalog,
}

impl Archive {
    fn new(books: &[(&str, Vec<u8>)]) -> Self {
        let fixture = tempdir().unwrap();
        let root = fixture.path().to_path_buf();
        for (name, bytes) in books {
            fs::write(root.join(name), bytes).unwrap();
        }
        let catalog = BookCatalog::open(&root).unwrap();
        Self {
            _fixture: fixture,
            root,
            catalog,
        }
    }

    fn reconcile(&self) -> Reconciliation {
        let since = self.catalog.generation().unwrap();
        let scan = self.catalog.scan(&AtomicBool::new(false)).unwrap();
        self.catalog.publish(since, scan, 1).unwrap()
    }

    fn id(&self, name: &str) -> BookId {
        let result = self.reconcile();
        let index = result
            .scan
            .books
            .iter()
            .position(|book| book.path == Path::new(name))
            .unwrap();
        result.present[index].id.clone()
    }

    fn cover(&self, name: &str) -> std::io::Result<CoverResult> {
        self.catalog.cover(&self.id(name), Path::new(name))
    }

    fn cached(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.root.join(".archeion-native/cache"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".cover"))
            .collect();
        names.sort();
        names
    }
}

fn icacls(path: &Path, arguments: &[&str]) {
    let output = Command::new("icacls")
        .arg(path)
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn a_cover_is_generated_once_and_then_read_from_the_cache() {
    let book = epub(Declared::Item(
        "image/jpeg",
        Some(&image(640, 1000, ImageFormat::Jpeg)),
    ));
    let archive = Archive::new(&[("Book.epub", book.clone())]);

    let first = archive.cover("Book.epub").unwrap();
    let Cover::Image(png) = &first.cover else {
        panic!("{first:?}");
    };
    assert!(first.generated && first.cache_warning.is_none());
    // Scaled to fit 320 x 480 with the 640 x 1000 aspect ratio.
    assert_eq!(png_size(png), (307, COVER_HEIGHT));

    let second = archive.cover("Book.epub").unwrap();
    assert!(!second.generated);
    assert_eq!(second.cover, first.cover);
    assert_eq!(archive.cached().len(), 1);
    assert_eq!(fs::read(archive.root.join("Book.epub")).unwrap(), book);
}

/// A small, lossless image is below the resize bounds. The native decoded
/// path must preserve every source pixel (including transparency), both
/// when creating the cache and after reopening the catalog.
#[test]
fn decoded_covers_preserve_source_pixels_on_cold_and_warm_reads() {
    let expected = RgbaImage::from_raw(
        2,
        2,
        vec![10, 20, 30, 255, 90, 8, 7, 0, 0, 60, 10, 127, 1, 2, 3, 255],
    )
    .unwrap();
    let mut png = Cursor::new(Vec::new());
    expected.write_to(&mut png, ImageFormat::Png).unwrap();
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item("image/png", Some(png.get_ref()))),
    )]);
    let id = archive.id("Book.epub");
    let path = Path::new("Book.epub");
    let cold = archive.catalog.decoded_cover(&id, path).unwrap();
    assert!(cold.generated && cold.cache_warning.is_none());
    assert_eq!(cold.cover, Cover::Image(expected.clone()));
    let reopened = BookCatalog::open(&archive.root).unwrap();
    let warm = reopened.decoded_cover(&id, path).unwrap();
    assert!(!warm.generated && warm.cache_warning.is_none());
    assert_eq!(warm.cover, Cover::Image(expected));
}

#[test]
fn covers_follow_the_declared_image() {
    let small = image(100, 150, ImageFormat::Png);
    let archive = Archive::new(&[
        // A small image keeps its size.
        (
            "Small.epub",
            epub(Declared::Item("image/png", Some(&small))),
        ),
        // EPUB 2 declaration and a wide GIF.
        (
            "Legacy.epub",
            epub(Declared::Meta(&image(960, 300, ImageFormat::Gif))),
        ),
        (
            "Webp.epub",
            epub(Declared::Item(
                "image/webp",
                Some(&image(400, 600, ImageFormat::WebP)),
            )),
        ),
        // More than 16 Mi pixels, whose output still fits the allocation limit.
        (
            "Large.epub",
            epub(Declared::Item("image/gif", Some(&gif_screen(4_097)))),
        ),
    ]);

    let size = |name| match archive.cover(name).unwrap().cover {
        Cover::Image(png) => png_size(&png),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(size("Small.epub"), (100, 150));
    assert_eq!(size("Legacy.epub"), (COVER_WIDTH, 100));
    assert_eq!(size("Webp.epub"), (COVER_WIDTH, COVER_HEIGHT));
    assert_eq!(size("Large.epub"), (COVER_WIDTH, COVER_WIDTH));
}

#[test]
fn a_missing_or_unusable_cover_is_a_cached_result() {
    let mut oversized = image(1, 1, ImageFormat::Png);
    // Declare 12,001 x 1 pixels in the PNG header; the CRC no longer matches,
    // so only a decoder that ignores the dimension limit gets further.
    oversized[16..20].copy_from_slice(&12_001_u32.to_be_bytes());
    // A valid GIF whose 6,000 x 6,000 RGBA output exceeds the 128 MiB
    // allocation limit, although each side is within the dimension limit.
    let crowded = gif_screen(6_000);
    let archive = Archive::new(&[
        ("Plain.epub", epub(Declared::None)),
        (
            "Garbage.epub",
            epub(Declared::Item("image/jpeg", Some(b"not an image"))),
        ),
        ("Absent.epub", epub(Declared::Item("image/jpeg", None))),
        (
            "Page.epub",
            epub(Declared::Item(
                "application/xhtml+xml",
                Some(&image(10, 10, ImageFormat::Png)),
            )),
        ),
        (
            "Bitmap.epub",
            // A BMP signature: a format the thumbnailer does not accept.
            epub(Declared::Item("image/bmp", Some(b"BM\0\0\0\0\0\0\0\0"))),
        ),
        (
            "Oversized.epub",
            epub(Declared::Item("image/png", Some(&oversized))),
        ),
        (
            "Crowded.epub",
            epub(Declared::Item("image/gif", Some(&crowded))),
        ),
        (
            "Huge.epub",
            epub(Declared::Item(
                "image/png",
                Some(&vec![0; epub::MAX_COVER_BYTES as usize + 1]),
            )),
        ),
    ]);

    let plain = archive.cover("Plain.epub").unwrap();
    assert_eq!((plain.cover, plain.generated), (Cover::None, true));
    for name in [
        "Garbage.epub",
        "Absent.epub",
        "Page.epub",
        "Bitmap.epub",
        "Oversized.epub",
        "Crowded.epub",
        "Huge.epub",
    ] {
        let result = archive.cover(name).unwrap();
        assert_eq!(
            (result.cover, result.generated),
            (Cover::Unusable, true),
            "{name}"
        );
    }
    let again = archive.cover("Plain.epub").unwrap();
    assert_eq!((again.cover, again.generated), (Cover::None, false));
    let again = archive.cover("Garbage.epub").unwrap();
    assert_eq!((again.cover, again.generated), (Cover::Unusable, false));
    // Each book is still listed with its metadata.
    assert_eq!(archive.reconcile().present.len(), 8);
}

#[test]
fn a_changed_source_regenerates_and_replaces_its_cover() {
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item(
            "image/png",
            Some(&image(200, 300, ImageFormat::Png)),
        )),
    )]);
    let id = archive.id("Book.epub");
    let before = archive.cover("Book.epub").unwrap();
    assert_eq!(archive.cached().len(), 1);

    fs::write(
        archive.root.join("Book.epub"),
        epub(Declared::Item(
            "image/png",
            Some(&image(120, 90, ImageFormat::Png)),
        )),
    )
    .unwrap();
    let after = archive.cover("Book.epub").unwrap();

    assert!(after.generated);
    assert_ne!(after.cover, before.cover);
    let Cover::Image(png) = &after.cover else {
        panic!("{after:?}");
    };
    assert_eq!(png_size(png), (120, 90));
    // The new cover replaced the old one; the book keeps its identity.
    assert_eq!(archive.cached(), [format!("{id}.cover")]);
    assert_eq!(archive.id("Book.epub"), id);

    // An edit that keeps the size and restores the write time is still a new
    // revision.
    let path = archive.root.join("Book.epub");
    let mut bytes = fs::read(&path).unwrap();
    let written = fs::metadata(&path).unwrap().modified().unwrap();
    let damaged = bytes.len() / 4..bytes.len() / 2;
    bytes[damaged].iter_mut().for_each(|byte| *byte = !*byte);
    fs::write(&path, bytes).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(written)
        .unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);
    let edited = archive.cover("Book.epub").unwrap();
    assert!(edited.generated);
    assert_eq!(edited.cover, Cover::Unusable);
}

#[test]
fn a_damaged_cached_cover_is_regenerated() {
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item(
            "image/png",
            Some(&image(200, 300, ImageFormat::Png)),
        )),
    )]);
    let first = archive.cover("Book.epub").unwrap();
    let path = archive
        .root
        .join(".archeion-native/cache")
        .join(&archive.cached()[0]);
    let stored = fs::read(&path).unwrap();
    let header = stored.iter().position(|byte| *byte == b'\n').unwrap() + 1;
    let mut oversized = stored[..header].to_vec();
    oversized.resize(5 * 1024 * 1024, 0);
    for damaged in [
        // A torn thumbnail, and an empty file.
        stored[..stored.len() / 2].to_vec(),
        Vec::new(),
        // The right revision with an unknown payload, and an oversized file.
        [&stored[..header], b"nonsense".as_slice()].concat(),
        oversized,
    ] {
        fs::write(&path, damaged).unwrap();

        let regenerated = archive.cover("Book.epub").unwrap();

        assert!(regenerated.generated);
        assert_eq!(regenerated.cover, first.cover);
        assert_eq!(fs::read(&path).unwrap(), stored);
        assert!(!archive.cover("Book.epub").unwrap().generated);
    }
}

#[test]
fn an_unreadable_epub_fails_and_caches_nothing() {
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item(
            "image/png",
            Some(&image(20, 30, ImageFormat::Png)),
        )),
    )]);
    let id = archive.id("Book.epub");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(archive.root.join("Book.epub"))
        .unwrap();

    let error = archive
        .catalog
        .cover(&id, Path::new("Book.epub"))
        .unwrap_err();
    drop(held);

    // ERROR_SHARING_VIOLATION: the file is in use.
    assert_eq!(error.raw_os_error(), Some(32));
    // Another program's byte-range lock fails the read after the EPUB opened.
    let locker = fs::File::open(archive.root.join("Book.epub")).unwrap();
    locker.lock().unwrap();
    let error = archive
        .catalog
        .cover(&id, Path::new("Book.epub"))
        .unwrap_err();
    drop(locker);
    // ERROR_LOCK_VIOLATION.
    assert_eq!(error.raw_os_error(), Some(33));
    assert!(!archive.root.join(".archeion-native/cache").exists() || archive.cached().is_empty());
    let missing = archive
        .catalog
        .cover(&id, Path::new("Gone.epub"))
        .unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert!(archive.cover("Book.epub").unwrap().generated);
}

#[test]
fn a_cover_that_cannot_be_cached_is_still_returned() {
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item(
            "image/png",
            Some(&image(20, 30, ImageFormat::Png)),
        )),
    )]);
    let id = archive.id("Book.epub");
    let cache = archive.root.join(".archeion-native/cache");
    fs::create_dir_all(&cache).unwrap();
    icacls(&cache, &["/deny", "*S-1-1-0:(WD,AD)"]);
    let result = archive.catalog.cover(&id, Path::new("Book.epub"));
    icacls(&cache, &["/remove:d", "*S-1-1-0"]);

    let result = result.unwrap();
    assert!(matches!(result.cover, Cover::Image(_)));
    assert_eq!(
        result.cache_warning.map(|error| error.kind()),
        Some(ErrorKind::PermissionDenied)
    );
    assert!(archive.cached().is_empty());
}

/// Development measurement of cover generation and cache hits. Run with
/// `cargo test --locked --release -p domain --test book_covers measures_cover_workloads -- --ignored --nocapture`.
#[test]
#[ignore = "development-only cover measurement"]
fn measures_cover_workloads() {
    use std::time::{Duration, Instant};

    fn report(case: &str, mut runs: Vec<Duration>) {
        let samples: Vec<_> = runs.iter().map(Duration::as_micros).collect();
        runs.sort();
        println!(
            "cover measurement: case={case} runs={} median_ms={:.2} min_ms={:.2} max_ms={:.2} samples_us={samples:?}",
            runs.len(),
            runs[runs.len() / 2].as_secs_f64() * 1e3,
            runs[0].as_secs_f64() * 1e3,
            runs[runs.len() - 1].as_secs_f64() * 1e3,
        );
    }

    let cover = image(1600, 2400, ImageFormat::Jpeg);
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item("image/jpeg", Some(&cover))),
    )]);
    let id = archive.id("Book.epub");
    let cache = archive.root.join(".archeion-native/cache");
    let path = Path::new("Book.epub");
    let mut generated = Vec::new();
    for _ in 0..5 {
        for name in fs::read_dir(&cache).into_iter().flatten() {
            fs::remove_file(name.unwrap().path()).unwrap();
        }
        let started = Instant::now();
        let result = archive.catalog.cover(&id, path).unwrap();
        generated.push(started.elapsed());
        assert!(result.generated && matches!(result.cover, Cover::Image(_)));
    }
    report("generate-1600x2400-jpeg", generated);
    let mut hits = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let result = archive.catalog.cover(&id, path).unwrap();
        hits.push(started.elapsed());
        assert!(!result.generated);
    }
    report("cache-hit", hits);
    println!("cover measurement: cover_jpeg_bytes={} ", cover.len());
}

#[test]
fn existing_png_cache_migrates_without_regenerating_the_epub() {
    // Construct the legacy PNG independently of the catalog's encoders.
    let expected = RgbaImage::from_raw(2, 1, vec![20, 40, 60, 127, 1, 2, 3, 255]).unwrap();
    let mut png = Cursor::new(Vec::new());
    expected.write_to(&mut png, ImageFormat::Png).unwrap();
    let archive = Archive::new(&[(
        "Book.epub",
        epub(Declared::Item("image/png", Some(png.get_ref()))),
    )]);
    let id = archive.id("Book.epub");
    let path = Path::new("Book.epub");
    assert!(archive.catalog.decoded_cover(&id, path).unwrap().generated);
    let cache = archive
        .root
        .join(".archeion-native/cache")
        .join(&archive.cached()[0]);
    // The persisted cover format prefixes its source revision on one line.
    // Keep the real current revision and write the legacy PNG payload.
    let bytes = fs::read(&cache).unwrap();
    let header = bytes.iter().position(|byte| *byte == b'\n').unwrap() + 1;
    let legacy = [&bytes[..header], png.get_ref().as_slice()].concat();
    fs::write(&cache, &legacy).unwrap();
    let reopened = BookCatalog::open(&archive.root).unwrap();
    let migrated = reopened.decoded_cover(&id, path).unwrap();
    assert!(!migrated.generated && migrated.cache_warning.is_none());
    assert_eq!(migrated.cover, Cover::Image(expected.clone()));
    assert_ne!(
        fs::read(&cache).unwrap(),
        legacy,
        "legacy cache was not migrated"
    );
    let warm = BookCatalog::open(&archive.root)
        .unwrap()
        .decoded_cover(&id, path)
        .unwrap();
    assert!(!warm.generated && warm.cache_warning.is_none());
    assert_eq!(warm.cover, Cover::Image(expected));
}
