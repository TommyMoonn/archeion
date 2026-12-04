use epub::{Container, NavigationTarget, Publication, ReferenceProblem};
use std::{fs::File, io::Write, path::PathBuf};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const CONTAINER: &str = r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
const TEXT: &str = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Sample</title></head><body><p id="opening">Publisher sample text.</p></body></html>"#;
const CHAPTER: &str =
    r#"<item id="chapter" href="Text/start.xhtml" media-type="application/xhtml+xml"/>"#;

fn publication(version: &str, manifest: &str, spine: &str) -> String {
    format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf" version="{version}" unique-identifier="publisher-id">
      <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
        <dc:identifier id="publisher-id">urn:archeion:fixture</dc:identifier>
        <dc:title>Publisher sample</dc:title><dc:language>en</dc:language>
        <meta property="dcterms:modified">2026-11-28T00:00:00Z</meta>
      </metadata><manifest>{manifest}</manifest>{spine}
    </package>"#
    )
}

// All fixture text is authored for this repository and covered by its GPL-3.0-only license.
fn book(container: &str, package: &str, entries: &[(&str, &str)]) -> (TempDir, PathBuf) {
    book_at(container, "OPS/book.opf", package, entries)
}

fn book_at(
    container: &str,
    package_path: &str,
    package: &str,
    entries: &[(&str, &str)],
) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.epub");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (path, source) in [
        ("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", container),
        (package_path, package),
    ]
    .into_iter()
    .chain(entries.iter().copied())
    {
        zip.start_file(path, options).unwrap();
        zip.write_all(source.as_bytes()).unwrap();
    }
    drop(zip.finish().unwrap());
    (dir, path)
}

#[test]
fn ocf_protection_controls_spine_navigation_and_original_byte_reads() {
    let manifest = format!(
        r#"{CHAPTER}
        <item id="locked" href="Text/locked%20chapter.xhtml" media-type="application/xhtml+xml"/>
        <item id="font" href="Font/sample.otf" media-type="font/otf"/>
        <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
    );
    let inventory = r##"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"
        xmlns:enc="http://www.w3.org/2001/04/xmlenc#" xmlns:ds="http://www.w3.org/2000/09/xmldsig#">
        <enc:EncryptedKey Id="fixture-key">
          <enc:CipherData><enc:CipherValue>ZXhhbXBsZQ==</enc:CipherValue></enc:CipherData>
        </enc:EncryptedKey>
        <enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/>
          <ds:KeyInfo><ds:RetrievalMethod URI="#fixture-key"/></ds:KeyInfo>
          <enc:CipherData><enc:CipherReference URI="OPS/Text/locked%20chapter.xhtml"/></enc:CipherData>
        </enc:EncryptedData>
        <enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
          <enc:CipherData><enc:CipherReference URI="OPS/Font/sample.otf"/></enc:CipherData>
        </enc:EncryptedData>
        </encryption>"##;
    let nav = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><nav epub:type="toc"><ol>
        <li><a href="Text/locked%20chapter.xhtml">Locked chapter</a></li>
        <li><a href="Text/start.xhtml">Readable chapter</a></li>
        </ol></nav></html>"#;
    let entries = [
        ("META-INF/encryption.xml", inventory),
        ("OPS/Text/start.xhtml", TEXT),
        ("OPS/Text/locked chapter.xhtml", TEXT),
        ("OPS/Font/sample.otf", "font bytes"),
        ("OPS/nav.xhtml", nav),
    ];
    let pkg = publication(
        "3.0",
        &manifest,
        r#"<spine><itemref idref="locked"/><itemref idref="chapter"/></spine>"#,
    );
    let (_dir, path) = book(CONTAINER, &pkg, &entries);
    let mut book_model = Publication::open(&path).unwrap();
    assert_eq!(
        book_model.spine()[0].reading_resource,
        Err(ReferenceProblem::Encrypted)
    );
    assert_eq!(
        book_model.spine()[1].reading_resource.as_deref(),
        Ok("chapter")
    );
    let contents = book_model.navigation().contents;
    assert_eq!(
        contents[0].target,
        NavigationTarget::Broken {
            href: "Text/locked%20chapter.xhtml".into(),
            problem: ReferenceProblem::Encrypted,
        }
    );
    assert_eq!(contents[1].target, local("OPS/Text/start.xhtml", None));

    let mut container = Container::open(&path).unwrap();
    assert_eq!(
        container.read_resource("OPS/Text/start.xhtml").unwrap(),
        TEXT.as_bytes()
    );
    for (member, detail) in [
        ("OPS/Text/locked chapter.xhtml", "Encrypted"),
        ("OPS/Font/sample.otf", "Obfuscated"),
    ] {
        assert!(
            container
                .read_resource(member)
                .unwrap_err()
                .to_string()
                .contains(detail)
        );
    }

    let pkg = publication(
        "3.0",
        &manifest,
        r#"<spine><itemref idref="locked"/></spine>"#,
    );
    let (_dir, path) = book(CONTAINER, &pkg, &entries);
    let error = Publication::open(&path).err().unwrap();
    assert!(error.to_string().contains("no usable primary reading item"));

    let ambiguous = inventory.replace(
        "</enc:CipherData>",
        r#"<enc:CipherReference URI="OPS/Text/start.xhtml"/></enc:CipherData>"#,
    );
    let (_dir, path) = book(CONTAINER, &pkg, &[("META-INF/encryption.xml", &ambiguous)]);
    let error = Container::open(&path).err().unwrap();
    assert!(format!("{error:#}").contains("Multiple EPUB cipher references"));
}

#[test]
fn rejects_unbounded_path_work_from_failed_package_and_navigation_references() {
    let base = format!("{}/", vec!["a".repeat(128); 32].join("/"));
    let escaped = format!("{}private.xhtml", "../".repeat(33));
    let rejected_items: String = (0..4_500)
        .map(|i| {
            format!(r#"<item id="broken{i}" href="{escaped}" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    let package_path = format!("{base}book.opf");
    let container = CONTAINER.replace("OPS/book.opf", &package_path);
    let spine = r#"<spine><itemref idref="chapter"/></spine>"#;
    let pkg = publication("3.0", &format!("{CHAPTER}{rejected_items}"), spine);
    let chapter_path = format!("{base}Text/start.xhtml");
    let (_dir, path) = book_at(&container, &package_path, &pkg, &[(&chapter_path, TEXT)]);
    let error = Publication::open(&path).err().unwrap();
    assert!(error.to_string().contains("manifest path work limit"));

    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
        ),
        spine,
    );
    let nav_entries = format!(r#"<li><a href="{escaped}">Unavailable</a></li>"#).repeat(4_500);
    let nav = format!(
        r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><nav epub:type="toc"><ol>{nav_entries}</ol></nav></html>"#
    );
    let nav_path = format!("{base}nav.xhtml");
    let (_dir, path) = book_at(
        &container,
        &package_path,
        &pkg,
        &[(&chapter_path, TEXT), (&nav_path, &nav)],
    );
    let mut book_model = Publication::open(&path).unwrap();
    assert_eq!(
        book_model.spine()[0].reading_resource.as_deref(),
        Ok("chapter")
    );
    let navigation = book_model.navigation();
    assert!(navigation.contents.is_empty());
    assert!(
        navigation.issues[0]
            .detail
            .contains("navigation path work limit")
    );
}

#[test]
fn bounds_work_for_reused_fallback_identifiers_and_overlapping_labels() {
    let long_id = "a".repeat(1024 * 1024);
    let manifest = format!(
        r#"<item id="short" href="other.bin" media-type="application/octet-stream" fallback="{long_id}"/>
        <item id="{long_id}" href="Text/start.xhtml" media-type="application/xhtml+xml"/>"#
    );
    let repeated = r#"<itemref idref="short"/>"#.repeat(20);
    let pkg = publication("3.0", &manifest, &format!("<spine>{repeated}</spine>"));
    let (_dir, path) = book(CONTAINER, &pkg, &[("OPS/Text/start.xhtml", TEXT)]);
    let error = Publication::open(&path).err().unwrap();
    assert!(error.to_string().contains("spine reference work limit"));

    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
        ),
        r#"<spine><itemref idref="chapter"/></spine>"#,
    );
    let nested = r#"<nav epub:type="toc"><ol><li><a href="Text/start.xhtml">"#;
    let nav = format!(
        r#"<html xmlns:epub="http://www.idpf.org/2007/ops">{0}{1}{2}</html>"#,
        nested.repeat(20),
        long_id,
        "</a></li></ol></nav>".repeat(20),
    );
    let (_dir, path) = book(
        CONTAINER,
        &pkg,
        &[("OPS/Text/start.xhtml", TEXT), ("OPS/nav.xhtml", &nav)],
    );
    let mut book_model = Publication::open(&path).unwrap();
    assert_eq!(
        book_model.spine()[0].reading_resource.as_deref(),
        Ok("chapter")
    );
    let navigation = book_model.navigation();
    assert!(navigation.contents.is_empty());
    assert!(
        navigation.issues[0]
            .detail
            .contains("navigation label work limit")
    );
}

#[test]
fn declared_ncx_replaces_all_broken_contents_without_erasing_publisher_entries() {
    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
            <item id="unsupported" href="unreadable.bin" media-type="application/octet-stream"/>
            <item id="foreign" href="foreign.bin" media-type="application/octet-stream" fallback="chapter"/>"#
        ),
        r#"<spine toc="ncx"><itemref idref="chapter"/></spine>"#,
    );
    let preferred_source = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
        <nav epub:type="toc"><ol><li><span>Part One</span><ol><li>
        <a href="Text/absent.xhtml">Broken publisher entry</a></li>
        <li><a href="unreadable.bin">Unsupported publisher entry</a></li></ol></li></ol></nav>
        <nav epub:type="page-list"><ol><li><a href="Text/start.xhtml#opening">1</a></li></ol></nav>
        </body></html>"#;
    let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap><navPoint><navLabel><text>NCX chapter</text></navLabel><content src="Text/start.xhtml#opening"/></navPoint></navMap></ncx>"#;
    let open_with_navigation = |source: &str| {
        let (_dir, path) = book(
            CONTAINER,
            &pkg,
            &[
                ("OPS/Text/start.xhtml", TEXT),
                ("OPS/nav.xhtml", source),
                ("OPS/toc.ncx", ncx),
                ("OPS/unreadable.bin", "unsupported"),
                ("OPS/foreign.bin", "foreign"),
            ],
        );
        Publication::open(&path).unwrap().navigation()
    };
    let nav = open_with_navigation(preferred_source);
    assert_eq!(nav.contents[0].label, "NCX chapter");
    assert_eq!(
        nav.contents[0].target,
        local("OPS/Text/start.xhtml", Some("opening"))
    );
    assert_eq!(nav.pages[0].label, "1");
    assert_eq!(nav.broken_preferred_contents[0].label, "Part One");
    let broken = &nav.broken_preferred_contents[1];
    assert_eq!(
        (broken.label.as_str(), broken.depth),
        ("Broken publisher entry", 1)
    );
    assert_eq!(
        broken.target,
        NavigationTarget::Broken {
            href: "Text/absent.xhtml".into(),
            problem: ReferenceProblem::Undeclared,
        }
    );
    assert_eq!(
        nav.broken_preferred_contents[2].target,
        NavigationTarget::Broken {
            href: "unreadable.bin".into(),
            problem: ReferenceProblem::UnsupportedMediaType,
        }
    );
    let foreign = preferred_source
        .replace("unreadable.bin", "foreign.bin")
        .replace("Unsupported publisher entry", "Entry with fallback");
    let preferred = open_with_navigation(&foreign);
    assert_eq!(preferred.contents[2].label, "Entry with fallback");
    assert_eq!(preferred.contents[2].target, local("OPS/foreign.bin", None));
    assert!(preferred.broken_preferred_contents.is_empty());
}

#[test]
fn oversized_xml_is_unavailable_in_spine_and_navigation() {
    let manifest = format!(
        r#"{CHAPTER}<item id="large" href="large.xhtml" media-type="application/xhtml+xml"/>
        <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
    );
    let nav = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><nav epub:type="toc"><ol>
        <li><a href="large.xhtml">Oversized chapter</a></li>
        <li><a href="Text/start.xhtml">Readable chapter</a></li>
        </ol></nav></html>"#;
    let padding = " ".repeat(8 * 1024 * 1024 + 1 - TEXT.len());
    let large = format!("{TEXT}{padding}");
    let entries = [
        ("OPS/large.xhtml", large.as_str()),
        ("OPS/Text/start.xhtml", TEXT),
        ("OPS/nav.xhtml", nav),
    ];
    let pkg = publication(
        "3.0",
        &manifest,
        r#"<spine><itemref idref="large"/><itemref idref="chapter"/></spine>"#,
    );
    let (_dir, path) = book(CONTAINER, &pkg, &entries);
    let mut book_model = Publication::open(&path).unwrap();
    assert_eq!(
        book_model.spine()[0].reading_resource,
        Err(ReferenceProblem::ResourceTooLarge)
    );
    assert_eq!(
        book_model.spine()[1].reading_resource.as_deref(),
        Ok("chapter")
    );
    let contents = book_model.navigation().contents;
    assert_eq!(
        contents[0].target,
        NavigationTarget::Broken {
            href: "large.xhtml".into(),
            problem: ReferenceProblem::ResourceTooLarge,
        }
    );
    assert_eq!(contents[1].target, local("OPS/Text/start.xhtml", None));

    let pkg = publication(
        "3.0",
        &manifest,
        r#"<spine><itemref idref="large"/></spine>"#,
    );
    let (_dir, path) = book(CONTAINER, &pkg, &entries);
    let error = Publication::open(&path).err().unwrap();
    assert!(error.to_string().contains("no usable primary reading item"));
}

fn local(path: &str, fragment: Option<&str>) -> NavigationTarget {
    NavigationTarget::Local {
        path: path.to_owned(),
        fragment: fragment.map(str::to_owned),
    }
}

#[test]
fn epub3_preserves_spine_order_primary_items_and_publisher_navigation_lists() {
    let package = publication(
        "3.0",
        &format!(
            r#"
          <item id="last" href="Text/last%20chapter.xhtml" media-type="application/xhtml+xml"/>
          {CHAPTER}
          <item id="notes" href="Text/notes.xhtml" media-type="application/xhtml+xml"/>
          <item id="nav" href="Navigation/nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
        "#
        ),
        r#"<spine><itemref idref="chapter"/><itemref idref="notes" linear="no"/><itemref idref="last" linear="yes"/></spine>"#,
    );
    let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
      <head><title>Navigation</title></head><body>
      <nav epub:type="toc"><ol>
        <li><span>Part I: A beginning</span><ol>
          <li><a href="../Text/start.xhtml#Ch%C3%A9">An <em>unexpected</em> start</a></li>
          <li><a href="../Text/last%20chapter.xhtml"><img src="ending.png" alt="The End"/></a></li>
        </ol></li>
      </ol></nav>
      <nav epub:type="landmarks"><ol><li><a href="../Text/start.xhtml" epub:type="bodymatter"><img src="opening.png" title="Read first"/></a></li></ol></nav>
      <nav epub:type="page-list"><ol><li><a href="../Text/start.xhtml#opening" title="i"><img src="page.png"/></a></li></ol></nav>
      </body></html>"#;
    let (_dir, path) = book(
        CONTAINER,
        &package,
        &[
            ("OPS/Text/start.xhtml", TEXT),
            ("OPS/Text/last chapter.xhtml", TEXT),
            ("OPS/Text/notes.xhtml", TEXT),
            ("OPS/Navigation/nav.xhtml", nav),
        ],
    );
    let mut publication = Publication::open(&path).unwrap();
    assert_eq!(publication.package_path(), "OPS/book.opf");
    let spine = publication
        .spine()
        .iter()
        .map(|item| {
            (
                item.idref.as_str(),
                item.linear,
                item.reading_resource.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        spine,
        [
            ("chapter", true, Ok("chapter")),
            ("notes", false, Ok("notes")),
            ("last", true, Ok("last"))
        ]
    );
    let last = publication
        .resource_at("OPS/Text/last chapter.xhtml")
        .unwrap();
    assert_eq!(
        (last.id.as_str(), last.href.as_str()),
        ("last", "Text/last%20chapter.xhtml")
    );
    let nav = publication.navigation();
    let contents: Vec<_> = nav
        .contents
        .iter()
        .map(|entry| (entry.label.as_str(), entry.depth, &entry.target))
        .collect();
    assert_eq!(
        contents,
        [
            ("Part I: A beginning", 0, &NavigationTarget::Group),
            (
                "An unexpected start",
                1,
                &local("OPS/Text/start.xhtml", Some("Ch\u{e9}"))
            ),
            ("The End", 1, &local("OPS/Text/last chapter.xhtml", None)),
        ]
    );
    assert_eq!(nav.landmarks[0].label, "Read first");
    assert_eq!(nav.pages[0].label, "i");
    assert_eq!(
        nav.pages[0].target,
        local("OPS/Text/start.xhtml", Some("opening"))
    );
    assert!(nav.issues.is_empty());
}

#[test]
fn epub3_landmarks_and_pages_require_a_reading_document() {
    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}
            <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
            <item id="font" href="sample.otf" media-type="font/otf"/>"#
        ),
        r#"<spine><itemref idref="chapter"/></spine>"#,
    );
    let source = r#"<html xmlns:epub="http://www.idpf.org/2007/ops">
      <nav epub:type="toc"><ol><li><a href="Text/start.xhtml">Chapter</a></li></ol></nav>
      <nav epub:type="landmarks"><ol>
        <li><a epub:type="cover" href="sample.otf">Unavailable cover</a></li>
        <li><a epub:type="bodymatter" href="Text/start.xhtml">Read first</a></li>
      </ol></nav>
      <nav epub:type="page-list"><ol>
        <li><a href="sample.otf">Unavailable page</a></li>
        <li><a href="Text/start.xhtml#opening">1</a></li>
      </ol></nav></html>"#;
    let (_dir, path) = book(
        CONTAINER,
        &pkg,
        &[
            ("OPS/Text/start.xhtml", TEXT),
            ("OPS/nav.xhtml", source),
            ("OPS/sample.otf", "font"),
        ],
    );
    let nav = Publication::open(&path).unwrap().navigation();
    let broken = NavigationTarget::Broken {
        href: "sample.otf".into(),
        problem: ReferenceProblem::UnsupportedMediaType,
    };
    assert_eq!(nav.landmarks[0].target, broken);
    assert_eq!(nav.landmarks[1].target, local("OPS/Text/start.xhtml", None));
    assert_eq!(nav.pages[0].target, broken);
    assert_eq!(
        nav.pages[1].target,
        local("OPS/Text/start.xhtml", Some("opening"))
    );
}

#[test]
fn epub2_reads_the_declared_ncx_and_retains_nested_publisher_labels() {
    let ncx_manifest = format!(
        r#"{CHAPTER}
      <item id="second" href="Text/second.xhtml" media-type="application/xhtml+xml"/>
      <item id="unused" href="Unused.ncx" media-type="application/x-dtbncx+xml"/>
      <item id="actual" href="Book.ncx" media-type="application/x-dtbncx+xml"/>
    "#
    );
    let pkg = publication(
        "2.0",
        &ncx_manifest,
        r#"<spine toc="actual"><itemref idref="chapter"/><itemref idref="second"/></spine>
        <guide><reference type="text" title="Begin Reading" href="Text/start.xhtml#opening"/></guide>"#,
    );
    let ncx = r#"<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
      <ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
      <head><meta name="dtb:uid" content="urn:archeion:fixture"/></head><docTitle><text>Publisher sample</text></docTitle>
      <navMap><navPoint id="p1" playOrder="1"><navLabel><text>I. Opening</text></navLabel><content src="Text/start.xhtml#opening"/>
        <navPoint id="p2" playOrder="2"><navLabel><text>II. Second &amp; last</text></navLabel><content src="Text/second.xhtml"/></navPoint>
      </navPoint></navMap></ncx>"#;
    let (_dir, path) = book(
        CONTAINER,
        &pkg,
        &[
            ("OPS/Book.ncx", ncx),
            ("OPS/Text/start.xhtml", TEXT),
            ("OPS/Text/second.xhtml", TEXT),
        ],
    );
    let mut publication = Publication::open(&path).unwrap();
    let nav = publication.navigation();
    assert!(nav.issues.is_empty());
    assert_eq!(
        nav.contents
            .iter()
            .map(|entry| (entry.label.as_str(), entry.depth))
            .collect::<Vec<_>>(),
        [("I. Opening", 0), ("II. Second & last", 1)]
    );
    assert_eq!(
        nav.contents[0].target,
        local("OPS/Text/start.xhtml", Some("opening"))
    );
    assert_eq!(nav.landmarks[0].label, "Begin Reading");
    assert_eq!(
        nav.landmarks[0].target,
        local("OPS/Text/start.xhtml", Some("opening"))
    );
}

#[test]
fn malformed_optional_nav_leaves_spine_available_and_uses_a_valid_ncx() {
    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#
        ),
        r#"<spine toc="ncx"><itemref idref="chapter"/></spine>"#,
    );
    let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap><navPoint><navLabel><text>First chapter</text></navLabel><content src="Text/start.xhtml"/></navPoint></navMap></ncx>"#;
    for entries in [
        vec![
            ("OPS/Text/start.xhtml", TEXT),
            ("OPS/nav.xhtml", "<html>"),
            ("OPS/toc.ncx", ncx),
        ],
        vec![("OPS/Text/start.xhtml", TEXT), ("OPS/toc.ncx", ncx)],
    ] {
        let (_dir, path) = book(CONTAINER, &pkg, &entries);
        let mut publication = Publication::open(&path).unwrap();
        assert_eq!(
            publication.spine()[0].reading_resource.as_deref(),
            Ok("chapter")
        );
        let nav = publication.navigation();
        assert_eq!(nav.contents[0].label, "First chapter");
        assert_eq!(nav.issues[0].source, "nav.xhtml");
    }
}

#[test]
fn keeps_broken_navigation_labels_and_resolves_only_declared_local_targets() {
    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
        ),
        r#"<spine><itemref idref="chapter"/></spine>"#,
    );
    let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
      <nav epub:type="toc"><ol>
        <li><a href="../../private.xhtml">Escaped</a></li>
        <li><a href="https://example.invalid/book">Remote</a></li>
        <li><a href="unlisted.xhtml">Unlisted</a></li>
        <li><a href="Text/start.xhtml#%00">Invalid fragment</a></li>
        <li><a href="Text/start.xhtml">Available</a></li>
      </ol></nav></body></html>"#;
    let (_dir, path) = book(
        CONTAINER,
        &pkg,
        &[
            ("OPS/Text/start.xhtml", TEXT),
            ("OPS/nav.xhtml", nav),
            ("OPS/unlisted.xhtml", TEXT),
        ],
    );
    let declared = Publication::open(&path).unwrap().navigation().contents;
    assert_eq!(
        declared
            .iter()
            .map(|entry| entry.label.as_str())
            .collect::<Vec<_>>(),
        [
            "Escaped",
            "Remote",
            "Unlisted",
            "Invalid fragment",
            "Available"
        ]
    );
    assert_eq!(
        declared[0].target,
        NavigationTarget::Broken {
            href: "../../private.xhtml".into(),
            problem: ReferenceProblem::UnsafePath,
        }
    );
    assert_eq!(
        declared[1].target,
        NavigationTarget::Broken {
            href: "https://example.invalid/book".into(),
            problem: ReferenceProblem::UnsupportedScheme,
        }
    );
    assert_eq!(
        declared[2].target,
        NavigationTarget::Broken {
            href: "unlisted.xhtml".into(),
            problem: ReferenceProblem::Undeclared,
        }
    );
    assert_eq!(
        declared[3].target,
        NavigationTarget::Broken {
            href: "Text/start.xhtml#%00".into(),
            problem: ReferenceProblem::InvalidFragment,
        }
    );
    assert_eq!(declared[4].target, local("OPS/Text/start.xhtml", None));
}

#[test]
fn handles_unavailable_spine_entries_and_preserves_authored_fallback_identity() {
    let pkg = publication(
        "3.0",
        &format!(
            r#"{CHAPTER}
          <item id="other" href="sample.bin" media-type="application/x-unknown" fallback="chapter"/>
          <item id="missing" href="Text/absent.xhtml" media-type="application/xhtml+xml"/>
          <item id="loop" href="loop.bin" media-type="application/x-unknown" fallback="loop"/>
        "#
        ),
        r#"<spine><itemref idref="other"/><itemref idref="missing"/><itemref idref="loop"/></spine>"#,
    );
    let (_dir, path) = book(CONTAINER, &pkg, &[("OPS/Text/start.xhtml", TEXT)]);
    let publication = Publication::open(&path).unwrap();
    assert_eq!(publication.spine()[0].idref, "other");
    assert_eq!(
        publication.spine()[0].reading_resource.as_deref(),
        Ok("chapter")
    );
    assert_eq!(
        publication.spine()[1].reading_resource,
        Err(ReferenceProblem::Missing)
    );
    assert_eq!(
        publication.spine()[2].reading_resource,
        Err(ReferenceProblem::InvalidFallback)
    );
}

#[test]
fn rejects_blocking_package_and_spine_errors_explicitly() {
    let alternate = r#"<item id="chapter" href="Other.xhtml" media-type="application/xhtml+xml"/>"#;
    let alias =
        r#"<item id="alias" href="Text/./start.xhtml" media-type="application/xhtml+xml"/>"#;
    let spine = r#"<spine><itemref idref="chapter"/></spine>"#;
    for (package, expected) in [
        ("<package>".to_owned(), "Malformed EPUB package XML"),
        (
            publication("3.0", &format!("{CHAPTER}{alternate}"), spine),
            "Duplicate EPUB manifest ID",
        ),
        (
            publication("3.0", &format!("{CHAPTER}{alias}"), spine),
            "Ambiguous EPUB manifest resource",
        ),
        (
            publication(
                "3.0",
                CHAPTER,
                r#"<spine><itemref idref="missing"/></spine>"#,
            ),
            "Unknown EPUB spine ID",
        ),
        (
            publication(
                "3.0",
                CHAPTER,
                r#"<spine><itemref idref="chapter" linear="no"/></spine>"#,
            ),
            "no usable primary reading item",
        ),
        (
            publication("3.0", CHAPTER, r#"<spine/>"#),
            "no usable primary reading item",
        ),
        (
            publication(
                "3.0",
                &CHAPTER.replace("Text/start.xhtml", "../../private.xhtml"),
                spine,
            ),
            "no usable primary reading item",
        ),
    ] {
        let (_dir, path) = book(CONTAINER, &package, &[("OPS/Text/start.xhtml", TEXT)]);
        let error = Publication::open(&path)
            .err()
            .expect("invalid publication opened");
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
    let unsafe_path = CONTAINER.replace("OPS/book.opf", "../private.opf");
    let (_dir, path) = book(&unsafe_path, &publication("3.0", CHAPTER, spine), &[]);
    assert!(
        format!("{:#}", Publication::open(&path).err().unwrap())
            .contains("Unsafe EPUB package path")
    );
}
