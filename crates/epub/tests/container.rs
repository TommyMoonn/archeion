use epub::{Container, MAX_LOCAL_EPUB_BYTES, parse_xml, resolve};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::PathBuf,
};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const CONTAINER_PATH: &str = "META-INF/container.xml";
const CONTAINER: &str =
    "<container><rootfiles><rootfile full-path='OPS/book.opf'/></rootfiles></container>";
const PACKAGE: &str = "<package><metadata/><manifest/><spine/></package>";

// Synthetic EPUB/XML bytes authored for this repository under its GPL-3.0-only license.
fn zip_bytes(entries: &[(&str, &[u8])], compression: CompressionMethod) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(compression);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn book_bytes(extra: &[(&str, &[u8])], compression: CompressionMethod) -> Vec<u8> {
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        (CONTAINER_PATH, CONTAINER.as_bytes()),
        ("OPS/book.opf", PACKAGE.as_bytes()),
    ];
    entries.extend_from_slice(extra);
    zip_bytes(&entries, compression)
}

fn local_book(bytes: &[u8]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Reading sample.EPUB");
    fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn open_error(bytes: &[u8]) -> String {
    let (_dir, path) = local_book(bytes);
    format!(
        "{:#}",
        Container::open(&path)
            .err()
            .expect("unsafe container opened")
    )
}

#[test]
fn reads_the_exact_entry_bytes_from_the_local_book() {
    let (_dir, path) = local_book(&book_bytes(
        &[("OPS/Notes.bin", b"\0\xffbytes")],
        CompressionMethod::Stored,
    ));
    let mut book = Container::open(&path).unwrap();
    assert_eq!(book.container_xml().unwrap(), CONTAINER);
    assert_eq!(book.read_resource("OPS/Notes.bin").unwrap(), b"\0\xffbytes");
    assert!(book.read_resource("OPS/notes.bin").is_err());
    assert!(book.read_resource("../OPS/Notes.bin").is_err());
}

#[test]
fn accepts_an_exactly_256_mib_container_and_rejects_one_extra_byte() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.epub");
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let write_contents = |writer: &mut ZipWriter<File>, padding| {
        writer.start_file("mimetype", options).unwrap();
        writer.write_all(b"application/epub+zip").unwrap();
        writer.start_file(CONTAINER_PATH, options).unwrap();
        writer.write_all(CONTAINER.as_bytes()).unwrap();
        writer.start_file("OPS/book.opf", options).unwrap();
        writer.write_all(PACKAGE.as_bytes()).unwrap();
        writer
            .start_file("large-unused-resource.bin", options)
            .unwrap();
        std::io::copy(&mut std::io::repeat(0).take(padding), writer).unwrap();
    };
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    write_contents(&mut writer, 0);
    let overhead = writer.finish().unwrap().metadata().unwrap().len();
    let mut writer = ZipWriter::new(File::create(&path).unwrap());
    write_contents(&mut writer, MAX_LOCAL_EPUB_BYTES - overhead);
    let file = writer.finish().unwrap();
    assert_eq!(file.metadata().unwrap().len(), 268_435_456);
    drop(file);

    let mut book = Container::open(&path).unwrap();
    assert_eq!(book.container_xml().unwrap(), CONTAINER);
    assert!(book.read_resource("large-unused-resource.bin").is_err());
    drop(book);
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(268_435_457).unwrap();
    drop(file);
    let error = Container::open(&path).err().expect("oversized file opened");
    assert!(error.to_string().contains("256 MiB"));
}

#[test]
fn rejects_excessive_directory_entries_before_opening_the_publication() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file(CONTAINER_PATH, options).unwrap();
    writer.write_all(CONTAINER.as_bytes()).unwrap();
    for index in 0..32_768 {
        writer
            .start_file(format!("OPS/member-{index}"), options)
            .unwrap();
    }
    let error = open_error(writer.finish().unwrap().get_ref());
    assert!(error.contains("too many entries"), "{error}");
}

#[test]
fn rejects_malformed_headers_and_does_not_return_corrupted_bytes() {
    let original = book_bytes(&[], CompressionMethod::Stored);
    let mut bytes = original.clone();
    bytes[0] = b'X';
    assert!(open_error(&bytes).contains("local file header"));

    let mut bytes = original.clone();
    let local = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, magic)| *magic == b"PK\x03\x04")
        .nth(1)
        .unwrap()
        .0;
    bytes[local + 30] = b'm';
    assert!(open_error(&bytes).contains("Invalid EPUB container"));

    let mut bytes = original;
    let payload = bytes
        .windows(CONTAINER.len())
        .position(|part| part == CONTAINER.as_bytes())
        .unwrap();
    bytes[payload + 1] = b'X';
    let (_dir, path) = local_book(&bytes);
    assert!(Container::open(&path).unwrap().container_xml().is_err());
}

#[test]
fn rejects_matching_member_headers_with_overlapping_byte_extents() {
    let mut bytes = zip_bytes(
        &[(CONTAINER_PATH, CONTAINER.as_bytes()), ("next.bin", b"x")],
        CompressionMethod::Stored,
    );
    let central = bytes
        .windows(4)
        .position(|magic| magic == b"PK\x01\x02")
        .unwrap();
    let overlapping_size = (CONTAINER.len() as u32 + 1).to_le_bytes();
    for field in [18, 22, central + 20, central + 24] {
        bytes[field..field + 4].copy_from_slice(&overlapping_size);
    }
    assert!(open_error(&bytes).contains("Overlapping EPUB ZIP members"));
}

#[test]
fn bounds_decompression_and_checks_actual_output() {
    let expanded = vec![b'x'; 8 * 1024 * 1024 + 1];
    let bytes = zip_bytes(&[(CONTAINER_PATH, &expanded)], CompressionMethod::Deflated);
    assert!(bytes.len() < 64 * 1024);
    let (_dir, path) = local_book(&bytes);
    let mut book = Container::open(&path).unwrap();
    assert!(format!("{:#}", book.container_xml().unwrap_err()).contains("decoded byte limit"));
    drop(book);

    // Both headers claim a small member, yet the compressed data produces more bytes.
    let mut bytes = bytes;
    let central = bytes
        .windows(4)
        .position(|magic| magic == b"PK\x01\x02")
        .unwrap();
    bytes[22..26].copy_from_slice(&64_u32.to_le_bytes());
    bytes[central + 24..central + 28].copy_from_slice(&64_u32.to_le_bytes());
    fs::write(&path, &bytes).unwrap();
    assert!(Container::open(&path).unwrap().container_xml().is_err());
}

#[test]
fn rejects_paths_outside_the_publication_and_duplicate_zip_names() {
    for name in [
        "../private",
        "OPS/../../private",
        "/absolute",
        "C:/device",
        "OPS\\alias",
    ] {
        assert!(
            open_error(&book_bytes(&[(name, b"x")], CompressionMethod::Stored))
                .contains("Unsafe EPUB entry path"),
            "{name}"
        );
    }
    let mut bytes = book_bytes(&[("abc", b"a"), ("def", b"b")], CompressionMethod::Stored);
    let positions: Vec<_> = bytes
        .windows(3)
        .enumerate()
        .filter_map(|(offset, name)| (name == b"def").then_some(offset))
        .collect();
    assert_eq!(positions.len(), 2);
    for offset in positions {
        bytes[offset..offset + 3].copy_from_slice(b"abc");
    }
    assert!(open_error(&bytes).contains("Duplicate EPUB entry"));

    for reference in [
        "../../private",
        "%2e%2e/%2e%2e/private",
        "%2Fetc/passwd",
        "//example.test/file",
        "https://example.test/file",
        "file:///secret",
        "C:/secret",
        "a%5Cb",
        "a%00b",
        "a%xyb",
    ] {
        assert_eq!(resolve("OPS/book.opf", reference), None, "{reference}");
    }
    assert_eq!(
        resolve("OPS/text/page.xhtml", "../images/a%20b.png#detail").as_deref(),
        Some("OPS/images/a b.png")
    );
    assert_eq!(
        resolve("OPS/text/page.xhtml", "#detail").as_deref(),
        Some("OPS/text/page.xhtml")
    );
}

#[cfg(windows)]
#[test]
fn rejects_network_and_device_file_paths() {
    use std::path::Path;
    for path in [
        r"\\example.invalid\share\sample.epub",
        r"\\?\UNC\example.invalid\share\sample.epub",
        r"\\.\C:\sample.epub",
        r"C:\NUL.epub",
        r"C:\sample:alternate.epub",
    ] {
        let error = Container::open(Path::new(path))
            .err()
            .expect("unsafe source opened");
        assert!(format!("{error:#}").contains("path"), "{path}: {error:#}");
    }
}

#[cfg(windows)]
#[test]
fn opens_a_local_volume_with_a_verbatim_unicode_filename() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Vi\u{1ec7}t \u{4e16}\u{754c}.EPUB");
    fs::write(&path, book_bytes(&[], CompressionMethod::Stored)).unwrap();
    let verbatim = fs::canonicalize(&path).unwrap();
    assert_eq!(
        Container::open(&path).unwrap().container_xml().unwrap(),
        CONTAINER
    );
    assert_eq!(
        Container::open(&verbatim).unwrap().container_xml().unwrap(),
        CONTAINER
    );
}

#[cfg(windows)]
#[test]
fn rejects_an_intermediate_junction_before_following_its_target() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    let link = dir.path().join("junction");
    fs::write(
        target.join("sample.epub"),
        book_bytes(&[], CompressionMethod::Stored),
    )
    .unwrap();
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "-"])
        .env("ARC_TEST_JUNCTION", &link)
        .env("ARC_TEST_TARGET", &target)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(
        b"New-Item -ItemType Junction -Path $env:ARC_TEST_JUNCTION -Target $env:ARC_TEST_TARGET -ErrorAction Stop | Out-Null\n"
    ).unwrap();
    let created = child.wait_with_output().unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(target.join("sample.epub").is_file());
    Container::open(&target.join("sample.epub")).unwrap();
    let error = Container::open(&link.join("sample.epub"))
        .err()
        .expect("junction was followed");
    assert!(
        format!("{error:#}").contains("Windows reparse point"),
        "{error:#}"
    );
    fs::remove_dir(&link).unwrap();
}

#[test]
fn validates_xml_structure_and_leaves_external_doctypes_inert() {
    let source = "<!DOCTYPE html SYSTEM 'file:///unused[local].dtd'><html><p>Text</p></html>";
    assert_eq!(
        parse_xml(source).unwrap().root_element().tag_name().name(),
        "html"
    );
    for invalid in [
        "<html><p></html>",
        "<?xml version='1.0'?><!-- before --><!DOCTYPE html [<!ENTITY a 'safe'><!ENTITY b '&a;&a;'>]><html>&b;</html>",
        "<!DOCTYPE html [<!ENTITY a SYSTEM 'file:///unused.dtd'>]><html>&a;</html>",
        "<!DOCTYPE html SYSTEM 'file:///unused.dtd'><html>&external;</html>",
    ] {
        assert!(parse_xml(invalid).is_err(), "{invalid}");
    }
    let nodes = format!("<root>{}</root>", "<x/>".repeat(250_001));
    assert!(parse_xml(&nodes).is_err());
}

#[test]
fn bounds_attribute_namespace_and_entity_work_before_building_the_xml_tree() {
    let attributes: String = (0..128).map(|id| format!(" a{id}='v'")).collect();
    let accepted = format!("<r{attributes}/>");
    assert_eq!(
        parse_xml(&accepted)
            .unwrap()
            .root_element()
            .attributes()
            .len(),
        128
    );
    let oversized = format!("<r{attributes} extra='v'/>");
    assert!(
        parse_xml(&oversized)
            .unwrap_err()
            .to_string()
            .contains("element attribute limit")
    );

    let bindings: String = (0..32)
        .map(|id| format!(" xmlns:n{id}='urn:n{id}'"))
        .collect();
    let accepted = format!("<r{bindings}><child/></r>");
    assert_eq!(
        parse_xml(&accepted)
            .unwrap()
            .root_element()
            .namespaces()
            .len(),
        32
    );
    let oversized = format!("<r{bindings}><child xmlns:more='urn:more'/></r>");
    assert!(
        parse_xml(&oversized)
            .unwrap_err()
            .to_string()
            .contains("namespace work limit")
    );

    let declaration = "<!DOCTYPE r [<!-- description --><!ENTITY name 'Reader & book'>]>";
    assert!(parse_xml(&format!("{declaration}<r>&name;</r>")).is_err());
    let declaration = "<!DOCTYPE r [<!-- description --><!ENTITY name 'Reader book'>]>";
    let document = format!("{declaration}<r>&name;</r>");
    assert_eq!(
        parse_xml(&document).unwrap().root_element().text(),
        Some("Reader book")
    );
    let excessive = format!("{declaration}<r>{}</r>", "&name;".repeat(65_537));
    assert!(
        parse_xml(&excessive)
            .unwrap_err()
            .to_string()
            .contains("entity expansion limit")
    );
}

#[test]
fn decodes_both_xml_utf16_byte_orders_and_rejects_truncation() {
    let source = "<?xml version='1.0' encoding='UTF-16'?><container>Vi\u{1ec7}t \u{4e16}\u{754c}</container>";
    for little in [true, false] {
        let mut bytes = if little {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        for unit in source.encode_utf16() {
            bytes.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        let (_dir, path) = local_book(&zip_bytes(
            &[(CONTAINER_PATH, &bytes)],
            CompressionMethod::Stored,
        ));
        assert_eq!(
            Container::open(&path).unwrap().container_xml().unwrap(),
            source
        );
        bytes.pop();
        fs::write(
            &path,
            zip_bytes(&[(CONTAINER_PATH, &bytes)], CompressionMethod::Stored),
        )
        .unwrap();
        assert!(Container::open(&path).unwrap().container_xml().is_err());
    }
}
