use anyhow::{Context as _, Result, ensure};
use epub::{
    Publication,
    location::{
        Address, Boundary, Endpoint, Location, RecoveryContext, Resolution, SourceTransition,
        TextProjection,
    },
};
use gpui::{
    App, AppContext, Bounds, Context, IntoElement, Pixels, Point, Render, Window, WindowBounds,
    WindowHandle, WindowOptions, div, list, point, prelude::*, px, rgb, size,
};
use renderer::{Book, Document, RenderStyle, Selection};
use std::{cell::Cell, fs, io::Write, path::Path, rc::Rc};
use zip::{ZipWriter, write::SimpleFileOptions};

type Caret = (usize, usize);

const MEMBER: &str = "OPS/chapter.xhtml";
const FIRST: &str = "Opening — Cafe\u{301} lanterns crossed the quiet harbor under a silver sky.";
const SECOND: &str = "Second paragraph brings the sailors home.";
const FIRST_HIT_PREFIX: &str = "Opening — ";
const POSITION_PREFIX: &str = "Opening — Cafe\u{301} lanterns crossed the quiet harbor under a ";
const SECOND_HIT_PREFIX: &str = "Second paragraph";
const EXCERPT: &str =
    "Cafe\u{301} lanterns crossed the quiet harbor under a silver sky.\n\nSecond paragraph";

struct Source {
    publication: Publication,
    identity: &'static str,
}

fn open(path: &Path, identity: &'static str) -> Result<(Source, Book)> {
    let mut publication = Publication::open(path)?;
    let book = Book::from_publication(&mut publication)?;
    Ok((
        Source {
            publication,
            identity,
        },
        book,
    ))
}

struct ProjectedRows<'a> {
    projection: TextProjection,
    rows: Vec<(usize, usize, &'a str)>,
}

impl<'a> ProjectedRows<'a> {
    fn new(document: &'a Document, chapter: usize) -> Result<Self> {
        let mut length = 0;
        let mut rows = Vec::new();
        let blocks = document
            .order()
            .chapter_len(chapter)
            .context("Missing chapter projection")?;
        for block in 0..blocks {
            let row = document
                .order()
                .row(chapter, block)
                .context("Missing chapter row")?;
            if let Some(part) = document.text_at(row).filter(|part| !part.is_empty()) {
                if !rows.is_empty() {
                    length += 2;
                }
                rows.push((row, length, part));
                length += part.len();
            }
        }
        let projection = TextProjection::from_blocks(rows.iter().map(|&(_, _, text)| text))?;
        Ok(Self { projection, rows })
    }

    fn caret_at(&self, endpoint: &Endpoint) -> Option<Caret> {
        let byte = self.projection.byte_at(endpoint.boundary)?;
        self.rows.iter().find_map(|&(row, start, text)| {
            let within = byte.checked_sub(start)?;
            (within <= text.len()).then_some((row, within))
        })
    }

    fn offset_at(&self, (row, byte): Caret) -> Option<usize> {
        let &(_, start, text) = self.rows.iter().find(|&&(index, _, _)| index == row)?;
        (byte <= text.len()).then(|| start + byte)
    }
}

fn capture(source: &mut Source, doc: &Document, start: Caret, end: Caret) -> Result<Location> {
    let (chapter, _) = doc.order().locate(start.0).context("Unknown start row")?;
    let view = ProjectedRows::new(doc, chapter)?;
    let document = source
        .publication
        .spine_document(chapter)
        .map_err(|why| anyhow::anyhow!("{why:?}"))?;
    let from = view
        .offset_at(start)
        .context("Start is outside the projection")?;
    let to = view
        .offset_at(end)
        .context("End is outside the projection")?;
    let endpoint = |byte| -> Result<Endpoint> {
        Ok(Endpoint {
            document: document.clone(),
            text_revision: view.projection.revision(),
            boundary: view
                .projection
                .boundary_at_byte(byte)
                .context("Invalid grapheme boundary")?,
        })
    };
    let address = if from == to {
        Address::Point(endpoint(from)?)
    } else {
        Address::Range {
            start: endpoint(from)?,
            end: endpoint(to)?,
            excerpt: view
                .projection
                .text()
                .get(from..to)
                .context("Invalid probe range")?
                .to_owned(),
        }
    };
    let location = Location::new(
        source.identity,
        source.publication.source_revision()?,
        address,
        RecoveryContext::default(),
    )?;
    Location::decode(&location.encode()?)
}

fn resolve<'a>(
    anchor: &Location,
    source: &mut Source,
    doc: &'a Document,
    transition: Option<&SourceTransition>,
) -> (Resolution, Option<ProjectedRows<'a>>) {
    let mut rows = None;
    let resolution = anchor.resolve(
        &mut source.publication,
        Some(source.identity),
        transition,
        |_, _, index| {
            let view = ProjectedRows::new(doc, index.context("Probe requires a spine document")?)?;
            let projection =
                TextProjection::from_blocks(view.rows.iter().map(|&(_, _, text)| text))?;
            rows = Some(view);
            Ok(projection)
        },
    );
    (resolution, rows)
}

fn transition(from: &mut Source, to: &mut Source) -> Result<SourceTransition> {
    ensure!(from.identity == to.identity, "Unrelated fixture sources");
    Ok(SourceTransition::from_authorized_writeback(
        from.identity,
        from.publication.inspect_source()?,
        to.publication.inspect_source()?,
    ))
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
    source: &mut Source,
    progress: &Location,
    range: &Location,
    writeback: Option<&SourceTransition>,
) -> Result<(Pixels, Point<Pixels>, Point<Pixels>)> {
    let (start, end, first, last, width) = {
        let doc = &handle.read(cx)?.document;
        let (Resolution::Valid(current_range), Some(rows)) = resolve(range, source, doc, writeback)
        else {
            anyhow::bail!("Range did not resolve");
        };
        let Address::Range { start, end, .. } = current_range.address() else {
            anyhow::bail!("Expected a range");
        };
        let start = rows.caret_at(start).context("Missing start geometry")?;
        let end = rows.caret_at(end).context("Missing end geometry")?;
        let (Resolution::Valid(current_point), Some(rows)) =
            resolve(progress, source, doc, writeback)
        else {
            anyhow::bail!("Position did not resolve");
        };
        let Address::Point(endpoint) = current_point.address() else {
            anyhow::bail!("Expected a point");
        };
        let caret = rows.caret_at(endpoint).context("Missing point geometry")?;
        ensure!(
            current_point.source_revision() == source.publication.source_revision()?
                && current_range.source_revision() == current_point.source_revision(),
            "Resolved locations must bind the committed source"
        );
        let point_hit = rehit(doc, caret)?;
        let recaptured_point = capture(source, doc, point_hit, point_hit)?;
        ensure!(
            matches!(recaptured_point.address(), Address::Point(endpoint) if endpoint.boundary == Boundary::Text(58)),
            "Position bounced to the wrong scalar boundary: {recaptured_point:?}"
        );
        ensure!(
            point_hit == caret && rehit(doc, start)? == start && rehit(doc, end)? == end,
            "Hit test changed a resolved boundary"
        );
        let recaptured = capture(source, doc, rehit(doc, start)?, rehit(doc, end)?)?;
        ensure!(
            matches!(recaptured.address(), Address::Range { start, end, excerpt }
                if start.boundary == Boundary::Text(10) && end.boundary == Boundary::Text(87) && excerpt == EXCERPT),
            "Wrong scalar range or rendered excerpt: {recaptured:?}"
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

    let (mut source, book) = open(&original_path, "authorized-book-1")?;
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
            capture(&mut source, doc, caret, caret)?,
            capture(&mut source, doc, start, end)?,
        )
    };
    let wide = verify_geometry(cx, window, &mut source, &progress, &range, None)?;

    window.update(cx, |surface, _, cx| {
        surface.width = px(340.);
        surface.document.list().remeasure();
        cx.notify();
    })?;
    frame(window, cx)?;
    let narrow = verify_geometry(cx, window, &mut source, &progress, &range, None)?;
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
    let font = verify_geometry(cx, window, &mut source, &progress, &range, None)?;
    ensure!(
        font.0 == narrow.0 && font.1 != narrow.1 && font.2.y > narrow.2.y,
        "Font change did not commit different caret geometry"
    );

    let (mut reopened, fresh_book) = open(&original_path, source.identity)?;
    install(cx, window, fresh_book)?;
    let fresh = verify_geometry(cx, window, &mut reopened, &progress, &range, None)?;
    ensure!(
        fresh == font,
        "Reopening the original changed committed geometry at the same settings"
    );
    let (mut metadata, fresh_book) = open(&edited_path, source.identity)?;
    ensure!(
        fresh_book.title == "After metadata writeback"
            && metadata.publication.source_revision()? != reopened.publication.source_revision()?,
        "Metadata writeback fixture did not change the revision"
    );
    install(cx, window, fresh_book)?;
    let proof = transition(&mut reopened, &mut metadata)?;
    verify_geometry(cx, window, &mut metadata, &progress, &range, Some(&proof))?;

    let doc = &window.read(cx)?.document;
    let stale_proof = transition(&mut metadata, &mut reopened)?;
    for unverified in [None, Some(&stale_proof)] {
        ensure!(
            matches!(
                resolve(&range, &mut metadata, doc, unverified).0,
                Resolution::Unresolved
            ),
            "Absent or stale transition evidence was bypassed"
        );
    }
    let encoded = String::from_utf8(range.encode()?)?;
    let invalid = encoded.replacen(r#""version":1"#, r#""version":2"#, 1);
    ensure!(
        Location::decode(invalid.as_bytes()).is_err(),
        "Unknown version was accepted"
    );
    let Address::Range {
        start,
        end,
        excerpt,
    } = range.address()
    else {
        anyhow::bail!("Expected captured range");
    };
    let mut endpoint = start.clone();
    endpoint.boundary = Boundary::Text(14); // Inside e plus combining acute.
    let invalid = Location::new(
        range.publication(),
        range.source_revision(),
        Address::Point(endpoint),
        RecoveryContext::default(),
    )?;
    ensure!(
        matches!(
            resolve(&invalid, &mut metadata, doc, Some(&proof)).0,
            Resolution::Invalid
        ),
        "Split grapheme was accepted"
    );
    ensure!(
        Location::new(
            range.publication(),
            range.source_revision(),
            Address::Range {
                start: end.clone(),
                end: start.clone(),
                excerpt: excerpt.clone(),
            },
            RecoveryContext::default()
        )
        .is_err(),
        "Reversed range was accepted"
    );
    let mut endpoint = end.clone();
    endpoint.boundary = Boundary::Text(u32::MAX);
    let invalid = Location::new(
        range.publication(),
        range.source_revision(),
        Address::Point(endpoint),
        RecoveryContext::default(),
    )?;
    ensure!(
        matches!(
            resolve(&invalid, &mut metadata, doc, Some(&proof)).0,
            Resolution::Invalid
        ),
        "Out-of-bounds address was accepted"
    );
    let (mut other, _) = open(&edited_path, "authorized-book-2")?;
    ensure!(
        matches!(
            resolve(&range, &mut other, doc, Some(&proof)).0,
            Resolution::Invalid
        ),
        "Wrong publication was accepted"
    );

    let (mut changed, book) = open(&changed_path, source.identity)?;
    install(cx, window, book)?;
    let changed_doc = &window.read(cx)?.document;
    for unverified in [None, Some(&proof)] {
        ensure!(
            matches!(
                resolve(&range, &mut changed, changed_doc, unverified).0,
                Resolution::Unresolved
            ),
            "Missing text was treated as proof of source continuity"
        );
    }
    let changed_writeback = transition(&mut source, &mut changed)?;
    ensure!(
        matches!(
            resolve(&range, &mut changed, changed_doc, Some(&changed_writeback)).0,
            Resolution::Invalid
        ),
        "Changed text did not detach"
    );
    for path in [&repeated_path, &duplicate_path] {
        let (mut ambiguous, book) = open(path, source.identity)?;
        install(cx, window, book)?;
        let proof = transition(&mut source, &mut ambiguous)?;
        ensure!(
            matches!(
                resolve(
                    &range,
                    &mut ambiguous,
                    &window.read(cx)?.document,
                    Some(&proof)
                )
                .0,
                Resolution::Unresolved
            ),
            "Guessed a location in {}",
            path.display()
        );
    }
    ensure!(
        matches!(
            resolve(&range, &mut reopened, &Document::default(), None).0,
            Resolution::Failed(_)
        ),
        "Unavailable layout/source projection did not report failure"
    );
    ensure!(
        open(&dir.path().join("missing.epub"), source.identity).is_err(),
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
