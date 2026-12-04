use anyhow::{Context as _, Result, ensure};
use epub::Publication;
use gpui::{
    App, AppContext, Bounds, Context, IntoElement, Pixels, Point, Render, Window, WindowBounds,
    WindowHandle, WindowOptions, div, list, point, prelude::*, px, rgb, size,
};
use renderer::{Book, Document, RenderStyle, Selection};
use sha2::{Digest, Sha256};
use std::{cell::Cell, fs, io::Write, path::Path, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;
use zip::{ZipWriter, write::SimpleFileOptions};

type Digest256 = [u8; 32];
type Caret = (usize, usize);

const VERSION: u16 = 1;
const MEMBER: &str = "OPS/chapter.xhtml";
const FIRST: &str = "Opening — Cafe\u{301} lanterns crossed the quiet harbor under a silver sky.";
const SECOND: &str = "Second paragraph brings the sailors home.";
const FIRST_HIT_PREFIX: &str = "Opening — ";
const POSITION_PREFIX: &str = "Opening — Cafe\u{301} lanterns crossed the quiet harbor under a ";
const SECOND_HIT_PREFIX: &str = "Second paragraph";
const EXCERPT: &str =
    "Cafe\u{301} lanterns crossed the quiet harbor under a silver sky.\n\nSecond paragraph";

#[derive(Clone, Debug, PartialEq, Eq)]
struct DocumentKey {
    package_member: String,
    spine_id: String,
    resource_id: String,
    member: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    // A stand-in for an independently authorized managed book, never an EPUB field.
    book: u8,
    revision: Digest256,
}

struct Source {
    binding: Binding,
    documents: Vec<DocumentKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Anchor {
    version: u16,
    binding: Binding,
    document: DocumentKey,
    text_revision: Digest256,
    start: u32,
    end: u32,
    excerpt: String,
}

enum Outcome {
    Valid(Caret, Caret),
    Unresolved,
    Invalid,
    Failed,
}

#[derive(Clone, Copy)]
struct AuthorizedWriteback {
    from: Binding,
    to: Binding,
}

fn open(path: &Path, book: u8) -> Result<(Source, Book)> {
    // Files in the probe's private temporary directory are immutable after creation.
    let revision = Sha256::digest(fs::read(path)?).into();
    let mut publication = Publication::open(path)?;
    let documents = publication
        .spine()
        .iter()
        .filter(|item| item.linear)
        .map(|item| {
            let id = item
                .reading_resource
                .as_ref()
                .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
            let resource = publication.resource(id).context("Spine resource absent")?;
            let member = resource
                .local_path()
                .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
            Ok(DocumentKey {
                package_member: publication.package_path().to_owned(),
                spine_id: item.idref.clone(),
                resource_id: id.clone(),
                member: member.to_owned(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let book_model = Book::from_publication(&mut publication)?;
    Ok((
        Source {
            binding: Binding { book, revision },
            documents,
        },
        book_model,
    ))
}

struct TextProjection<'a> {
    text: String,
    rows: Vec<(usize, usize, &'a str)>,
}

impl<'a> TextProjection<'a> {
    fn new(document: &'a Document, chapter: usize) -> Option<Self> {
        let mut text = String::new();
        let mut rows = Vec::new();
        for block in 0..document.order().chapter_len(chapter)? {
            let row = document.order().row(chapter, block)?;
            if let Some(part) = document.text_at(row) {
                if !rows.is_empty() {
                    text.push_str("\n\n");
                }
                rows.push((row, text.len(), part));
                text.push_str(part);
            }
        }
        Some(Self { text, rows })
    }

    fn byte_at_scalar(&self, index: u32) -> Option<usize> {
        self.text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain([self.text.len()])
            .nth(index as usize)
    }

    fn caret_at(&self, byte: usize) -> Option<Caret> {
        self.rows.iter().find_map(|&(row, start, text)| {
            let within = byte.checked_sub(start)?;
            is_boundary(text, within).then_some((row, within))
        })
    }

    fn scalar_at(&self, (row, byte): Caret) -> Option<u32> {
        let &(_, start, text) = self.rows.iter().find(|&&(index, _, _)| index == row)?;
        if !is_boundary(text, byte) {
            return None;
        }
        self.text[..start + byte].chars().count().try_into().ok()
    }
}

fn is_boundary(text: &str, byte: usize) -> bool {
    byte == text.len() || text.grapheme_indices(true).any(|(index, _)| index == byte)
}

fn capture(source: &Source, doc: &Document, start: Caret, end: Caret) -> Result<Anchor> {
    let (chapter, _) = doc.order().locate(start.0).context("Unknown start row")?;
    let view = TextProjection::new(doc, chapter).context("Missing text projection")?;
    let document = source.documents[chapter].clone();
    ensure!(
        source
            .documents
            .iter()
            .filter(|&key| key == &document)
            .count()
            == 1,
        "Cannot capture an ambiguous document"
    );
    let from = view.scalar_at(start).context("Invalid start boundary")?;
    let to = view.scalar_at(end).context("Invalid end boundary")?;
    ensure!(from <= to, "Reversed probe range");
    let excerpt =
        view.text[view.byte_at_scalar(from).unwrap()..view.byte_at_scalar(to).unwrap()].to_owned();
    Ok(Anchor {
        version: VERSION,
        binding: source.binding,
        document,
        text_revision: Sha256::digest(view.text.as_bytes()).into(),
        start: from,
        end: to,
        excerpt,
    })
}

fn resolve(
    anchor: &Anchor,
    source: &Source,
    doc: &Document,
    writeback: Option<AuthorizedWriteback>,
) -> Outcome {
    if anchor.version != VERSION
        || anchor.binding.book != source.binding.book
        || anchor.start > anchor.end
    {
        return Outcome::Invalid;
    }
    let same_revision = anchor.binding == source.binding;
    let confirmed_writeback =
        writeback.is_some_and(|proof| proof.from == anchor.binding && proof.to == source.binding);
    if !same_revision && !confirmed_writeback {
        return Outcome::Unresolved;
    }
    let mut matches = source
        .documents
        .iter()
        .enumerate()
        .filter(|(_, key)| *key == &anchor.document);
    let (Some((chapter, _)), None) = (matches.next(), matches.next()) else {
        return Outcome::Unresolved;
    };
    let Some(view) = TextProjection::new(doc, chapter) else {
        return Outcome::Failed;
    };
    let text_revision: Digest256 = Sha256::digest(view.text.as_bytes()).into();
    if anchor.text_revision != text_revision {
        return if same_revision
            || (anchor.start < anchor.end
                && !anchor.excerpt.is_empty()
                && !view.text.contains(&anchor.excerpt))
        {
            Outcome::Invalid
        } else {
            Outcome::Unresolved
        };
    }
    let (Some(start), Some(end)) = (
        view.byte_at_scalar(anchor.start),
        view.byte_at_scalar(anchor.end),
    ) else {
        return Outcome::Invalid;
    };
    if view.text.get(start..end) != Some(&anchor.excerpt) {
        return Outcome::Invalid;
    }
    match (view.caret_at(start), view.caret_at(end)) {
        (Some(start), Some(end)) => Outcome::Valid(start, end),
        _ => Outcome::Invalid,
    }
}

struct Surface {
    document: Document,
    font: &'static str,
    size: f32,
    width: Pixels,
}

impl Surface {
    fn new(book: Book) -> Self {
        let mut document = Document::default();
        document.install(book, Default::default());
        Self {
            document,
            font: "Georgia",
            size: 18.,
            width: px(740.),
        }
    }
}

impl Render for Surface {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.document.clear_visible_layouts();
        div().size_full().child(
            list(
                self.document.list().clone(),
                cx.processor(|surface, row, _, _| {
                    let style = RenderStyle {
                        font: surface.font,
                        size: surface.size,
                        line_height: 1.45,
                        spacing: 12.,
                        heading_scale: 1.,
                        heavier_text: false,
                        text: rgb(0x101010),
                        muted: rgb(0x606060),
                        link: rgb(0x0055aa),
                        selection: rgb(0xfce575),
                        quote: rgb(0x606060),
                    };
                    surface.document.render_block(row, &style, true)
                }),
            )
            .w(self.width)
            .h(px(600.))
            .min_h_0(),
        )
    }
}

fn frame(handle: WindowHandle<Surface>, cx: &mut App) -> Result<()> {
    cx.update_window(handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })?;
    Ok(())
}

fn geometry(doc: &Document, (row, byte): Caret) -> Result<Point<Pixels>> {
    let layouts = doc.visible_layouts();
    let (layout, _) = layouts.get(&row).with_context(|| {
        format!(
            "Row {row} did not paint, viewport {:?}, painted rows {:?}",
            doc.list().viewport_bounds(),
            layouts.keys().collect::<Vec<_>>()
        )
    })?;
    let point = layout
        .position_for_index(byte)
        .context("Committed caret unavailable")?;
    let hit = point + gpui::point(px(0.125), layout.line_height() / 2.);
    ensure!(
        doc.list().viewport_bounds().contains(&hit),
        "Caret is outside the viewport"
    );
    Ok(hit)
}

fn rehit(doc: &Document, caret: Caret) -> Result<Caret> {
    doc.text_hit(geometry(doc, caret)?, true)
        .context("Committed caret cannot be hit")
}

fn verify_geometry(
    cx: &mut App,
    handle: WindowHandle<Surface>,
    source: &Source,
    progress: &Anchor,
    range: &Anchor,
    writeback: Option<AuthorizedWriteback>,
) -> Result<(Pixels, Point<Pixels>, Point<Pixels>)> {
    let (start, end, first, last, width) = {
        let doc = &handle.read(cx)?.document;
        let Outcome::Valid(start, end) = resolve(range, source, doc, writeback) else {
            anyhow::bail!("Range did not resolve");
        };
        let Outcome::Valid(caret, same) = resolve(progress, source, doc, writeback) else {
            anyhow::bail!("Position did not resolve");
        };
        ensure!(caret == same, "Point resolved as a nonempty range");
        let point_hit = rehit(doc, caret)?;
        let recaptured_point = capture(source, doc, point_hit, point_hit)?;
        ensure!(
            recaptured_point.start == 58 && recaptured_point.end == 58,
            "Position bounced to the wrong scalar boundary: {recaptured_point:?}"
        );
        ensure!(
            point_hit == caret && rehit(doc, start)? == start && rehit(doc, end)? == end,
            "Hit test changed a resolved boundary"
        );
        let recaptured = capture(source, doc, rehit(doc, start)?, rehit(doc, end)?)?;
        ensure!(
            recaptured.start == 10 && recaptured.end == 87,
            "Unexpected scalar addresses: {recaptured:?}"
        );
        ensure!(
            recaptured.excerpt == EXCERPT,
            "Wrong rendered excerpt: {:?}",
            recaptured.excerpt
        );
        (
            start,
            end,
            geometry(doc, caret)?,
            geometry(doc, end)?,
            doc.list().viewport_bounds().size.width,
        )
    };
    handle.update(cx, |surface, _, cx| {
        surface.document.set_selection(Some(Selection {
            anchor: start,
            head: end,
        }));
        cx.notify();
    })?;
    frame(handle, cx)?;
    ensure!(
        handle.read(cx)?.document.selected_text().as_deref() == Some(EXCERPT),
        "Renderer selected different text"
    );
    Ok((width, first, last))
}

fn fixture(path: &Path, title: &str, text: &str, occurrences: usize) -> Result<()> {
    let mut zip = ZipWriter::new(fs::File::create(path)?);
    let opf = format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="uid">urn:archeion:location-probe</dc:identifier><dc:title>{title}</dc:title><dc:language>en</dc:language>
<meta property="dcterms:modified">2026-12-04T00:00:00Z</meta></metadata>
<manifest><item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>
<spine>{}</spine></package>"#,
        r#"<itemref idref="chapter"/>"#.repeat(occurrences)
    );
    let xhtml = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Probe</title></head><body>{text}</body></html>"#
    );
    for (name, bytes) in [
        ("mimetype", "application/epub+zip"),
        (
            "META-INF/container.xml",
            r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        ),
        ("OPS/book.opf", &opf),
        (MEMBER, &xhtml),
        (
            "OPS/nav.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol><li><a href="chapter.xhtml">Chapter</a></li></ol></nav></body></html>"#,
        ),
    ] {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(bytes.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}

fn run(cx: &mut App) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let original_path = dir.path().join("original.epub");
    let edited_path = dir.path().join("metadata.epub");
    let changed_path = dir.path().join("changed.epub");
    let repeated_path = dir.path().join("repeated.epub");
    let duplicate_path = dir.path().join("duplicate-spine.epub");
    let paragraphs = format!("<p>{FIRST}</p><p>{SECOND}</p>");
    fixture(&original_path, "Original", &paragraphs, 1)?;
    fixture(&edited_path, "After metadata writeback", &paragraphs, 1)?;
    fixture(
        &changed_path,
        "Original",
        &paragraphs.replace("lanterns", "boats"),
        1,
    )?;
    fixture(
        &repeated_path,
        "Original",
        &format!("<p>New context</p>{paragraphs}{paragraphs}"),
        1,
    )?;
    fixture(&duplicate_path, "Original", &paragraphs, 2)?;

    let (source, book) = open(&original_path, 1)?;
    let window = cx.open_window(
        WindowOptions {
            show: false,
            focus: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(780.), px(680.)),
            })),
            ..Default::default()
        },
        |_, cx| cx.new(|_| Surface::new(book)),
    )?;
    frame(window, cx)?;
    let (progress, range) = {
        let doc = &window.read(cx)?.document;
        ensure!(
            doc.text_at(0) == Some(FIRST) && doc.text_at(1) == Some(SECOND),
            "Rendered fixture text changed"
        );
        let start = rehit(doc, (0, FIRST_HIT_PREFIX.len()))?;
        let caret = rehit(doc, (0, POSITION_PREFIX.len()))?;
        let end = rehit(doc, (1, SECOND_HIT_PREFIX.len()))?;
        (
            capture(&source, doc, caret, caret)?,
            capture(&source, doc, start, end)?,
        )
    };
    let wide = verify_geometry(cx, window, &source, &progress, &range, None)?;

    window.update(cx, |surface, _, cx| {
        surface.width = px(340.);
        surface.document.list().remeasure();
        cx.notify();
    })?;
    frame(window, cx)?;
    let narrow = verify_geometry(cx, window, &source, &progress, &range, None)?;
    ensure!(
        narrow.0 < wide.0 && narrow.1.y > wide.1.y && narrow.2.y > wide.2.y,
        "Width change did not rewrap the selection"
    );

    window.update(cx, |surface, _, cx| {
        surface.font = "Segoe UI";
        surface.size = 27.;
        surface.document.list().remeasure();
        cx.notify();
    })?;
    frame(window, cx)?;
    let font = verify_geometry(cx, window, &source, &progress, &range, None)?;
    ensure!(
        font.0 == narrow.0 && font.1 != narrow.1 && font.2.y > narrow.2.y,
        "Font change did not commit different caret geometry"
    );

    let (reopened, fresh_book) = open(&original_path, 1)?;
    install(cx, window, fresh_book)?;
    let fresh = verify_geometry(cx, window, &reopened, &progress, &range, None)?;
    ensure!(
        fresh == font,
        "Reopening the original changed committed geometry at the same settings"
    );
    let (metadata, fresh_book) = open(&edited_path, 1)?;
    ensure!(
        fresh_book.title == "After metadata writeback" && metadata.binding != reopened.binding,
        "Metadata writeback fixture did not change the revision"
    );
    install(cx, window, fresh_book)?;
    let proof = AuthorizedWriteback {
        from: reopened.binding,
        to: metadata.binding,
    };
    verify_geometry(cx, window, &metadata, &progress, &range, Some(proof))?;

    let doc = &window.read(cx)?.document;
    ensure!(
        matches!(resolve(&range, &metadata, doc, None), Outcome::Unresolved),
        "Revision proof was bypassed"
    );
    let stale_proof = AuthorizedWriteback {
        from: metadata.binding,
        to: reopened.binding,
    };
    ensure!(
        matches!(
            resolve(&range, &metadata, doc, Some(stale_proof)),
            Outcome::Unresolved
        ),
        "Stale writeback proof was accepted"
    );
    let mut invalid = range.clone();
    invalid.version += 1;
    ensure!(
        matches!(
            resolve(&invalid, &metadata, doc, Some(proof)),
            Outcome::Invalid
        ),
        "Unknown version was accepted"
    );
    invalid = range.clone();
    invalid.start = 14; // Between e and the combining acute accent.
    invalid.end = 14;
    invalid.excerpt.clear();
    ensure!(
        matches!(
            resolve(&invalid, &metadata, doc, Some(proof)),
            Outcome::Invalid
        ),
        "Split grapheme was accepted"
    );
    invalid = range.clone();
    invalid.start = range.end + 1;
    ensure!(
        matches!(
            resolve(&invalid, &metadata, doc, Some(proof)),
            Outcome::Invalid
        ),
        "Reversed range was accepted"
    );
    invalid = range.clone();
    invalid.end = u32::MAX;
    ensure!(
        matches!(
            resolve(&invalid, &metadata, doc, Some(proof)),
            Outcome::Invalid
        ),
        "Out-of-bounds range was accepted"
    );
    let (other, _) = open(&edited_path, 2)?;
    ensure!(
        matches!(resolve(&range, &other, doc, Some(proof)), Outcome::Invalid),
        "Wrong publication was accepted"
    );

    let (changed, book) = open(&changed_path, 1)?;
    install(cx, window, book)?;
    let changed_doc = &window.read(cx)?.document;
    for unverified in [None, Some(proof)] {
        ensure!(
            matches!(
                resolve(&range, &changed, changed_doc, unverified),
                Outcome::Unresolved
            ),
            "Missing text was treated as proof of source continuity"
        );
    }
    let changed_writeback = AuthorizedWriteback {
        from: source.binding,
        to: changed.binding,
    };
    ensure!(
        matches!(
            resolve(&range, &changed, changed_doc, Some(changed_writeback)),
            Outcome::Invalid
        ),
        "Changed text did not detach"
    );
    for path in [&repeated_path, &duplicate_path] {
        let (ambiguous, book) = open(path, 1)?;
        install(cx, window, book)?;
        let proof = AuthorizedWriteback {
            from: source.binding,
            to: ambiguous.binding,
        };
        ensure!(
            matches!(
                resolve(&range, &ambiguous, &window.read(cx)?.document, Some(proof)),
                Outcome::Unresolved
            ),
            "Guessed a location in {}",
            path.display()
        );
    }
    ensure!(
        matches!(
            resolve(&range, &reopened, &Document::default(), None),
            Outcome::Failed
        ),
        "Unavailable layout/source projection did not report failure"
    );
    ensure!(
        open(&dir.path().join("missing.epub"), 1).is_err(),
        "Missing EPUB opened"
    );
    println!(
        "PASS native committed geometry: wide {wide:?}, narrow {narrow:?}, font/reopen {font:?}"
    );
    println!(
        "PASS logical position, independent range excerpt, metadata preservation, changed/detached, ambiguous, invalid and failed outcomes"
    );
    Ok(())
}

fn install(cx: &mut App, window: WindowHandle<Surface>, book: Book) -> Result<()> {
    window.update(cx, |surface, _, cx| {
        surface.document.install(book, Default::default());
        cx.notify();
    })?;
    frame(window, cx)
}

fn main() {
    let result = Rc::new(Cell::new(None));
    let completed = result.clone();
    gpui_platform::application().run(move |cx| {
        completed.set(Some(run(cx)));
        cx.quit();
    });
    result
        .take()
        .expect("GPUI did not launch")
        .expect("Location probe failed");
}
