use super::{CONTAINER, book, publication};
use epub::{
    Publication, ReferenceProblem,
    location::{
        Address, Boundary, DocumentIdentity, DocumentOrigin, Endpoint, Location, RecoveryContext,
        Resolution, SourceRevision, SourceTransition, TextProjection,
    },
};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use tempfile::TempDir;

const BOOK_ID: &str = "archive-local/book-a";
const START: &str = "<p>Alpha</p>";
const MIDDLE: &str = "<p>Middle</p>";
const ASIDE: &str = "<p>Publisher aside</p>";
const END: &str = "<p>Omega</p>";
const EMPTY: &str = "<svg/>";
const ORDER: &str = r#"<itemref idref="Foreign"/><itemref idref="aside" linear="no"/><itemref idref="middle"/><itemref idref="end"/>"#;
const MANIFEST: &str = r#"
    <item id="Foreign" href="Text/Foreign.dat" media-type="text/plain" fallback="Start"/>
    <item id="Start" href="Text/Ch%20One.xhtml" media-type="application/xhtml+xml"/>
    <item id="middle" href="Text/middle.xhtml" media-type="application/xhtml+xml"/>
    <item id="aside" href="Text/aside.xhtml" media-type="application/xhtml+xml"/>
    <item id="end" href="Text/end.xhtml" media-type="application/xhtml+xml"/>
    <item id="image" href="Text/diagram.svg" media-type="image/svg+xml"/>
"#;

fn fixture(title: &str, order: &str, start: &str, middle: &str) -> (TempDir, PathBuf) {
    let package = publication("3.0", MANIFEST, &format!("<spine>{order}</spine>")).replace(
        "<dc:title>Publisher sample</dc:title>",
        &format!("<dc:title>{title}</dc:title>"),
    );
    book(
        CONTAINER,
        &package,
        &[
            ("OPS/Text/Ch One.xhtml", start),
            ("OPS/Text/middle.xhtml", middle),
            ("OPS/Text/aside.xhtml", ASIDE),
            ("OPS/Text/end.xhtml", END),
            ("OPS/Text/diagram.svg", EMPTY),
        ],
    )
}

fn project(
    publication: &mut Publication,
    document: &DocumentIdentity,
    _: Option<usize>,
) -> anyhow::Result<TextProjection> {
    let bytes = publication.read_resource(&document.resource_id)?;
    let text = std::str::from_utf8(&bytes)?;
    if text == EMPTY {
        return TextProjection::from_blocks([]);
    }
    // These fixture members each contain one literal semantic block.
    let text = text
        .strip_prefix("<p>")
        .and_then(|s| s.strip_suffix("</p>"))
        .unwrap();
    TextProjection::from_blocks([text])
}

fn endpoint(publication: &mut Publication, index: usize, scalar: u32) -> Endpoint {
    let document = publication.spine_document(index).unwrap();
    let projection = project(publication, &document, Some(index)).unwrap();
    Endpoint {
        document,
        text_revision: projection.revision(),
        boundary: Boundary::Text(scalar),
    }
}

fn location(publication: &mut Publication, address: Address) -> Location {
    Location::new(
        BOOK_ID,
        publication.source_revision().unwrap(),
        address,
        RecoveryContext::default(),
    )
    .unwrap()
}

fn range(start: Endpoint, end: Endpoint, excerpt: &str) -> Address {
    Address::Range {
        start,
        end,
        excerpt: excerpt.into(),
    }
}

#[test]
fn revision_is_exact_and_snapshot_inspection_survives_handle_release() {
    let (_dir, path) = fixture("Original", ORDER, START, MIDDLE);
    let (_edited, replacement) = fixture("Edited", ORDER, START, MIDDLE);
    let exact: [u8; 32] = Sha256::digest(fs::read(&path).unwrap()).into();
    let exact_replacement: [u8; 32] = Sha256::digest(fs::read(&replacement).unwrap()).into();
    assert_ne!(exact, exact_replacement);
    let (original, anchor) = {
        let mut open = Publication::open(&path).unwrap();
        let start = endpoint(&mut open, 0, 0);
        let end = endpoint(&mut open, 0, 5);
        let anchor = location(&mut open, range(start, end, "Alpha"));
        let inspection = open.inspect_source().unwrap();
        assert_eq!(inspection.revision().digest(), exact);
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(fs::rename(&path, path.with_file_name("moved.epub")).is_err());
        (inspection, anchor)
    };
    fs::copy(&replacement, &path).unwrap();
    let mut open = Publication::open(&path).unwrap();
    let edited = open.inspect_source().unwrap();
    assert_eq!(edited.revision().digest(), exact_replacement);
    assert_eq!(open.source_metadata().title.as_deref(), Some("Edited"));
    assert!(matches!(
        anchor.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Unresolved
    ));
    let reversed = SourceTransition::from_authorized_writeback(BOOK_ID, edited, original);
    assert!(matches!(
        anchor.resolve(&mut open, Some(BOOK_ID), Some(&reversed), project),
        Resolution::Unresolved
    ));
    let unrelated = SourceTransition::from_authorized_writeback("other-book", original, edited);
    assert!(matches!(
        anchor.resolve(&mut open, Some(BOOK_ID), Some(&unrelated), project),
        Resolution::Unresolved
    ));
    let writeback = SourceTransition::from_authorized_writeback(BOOK_ID, original, edited);
    let Resolution::Valid(rebound) =
        anchor.resolve(&mut open, Some(BOOK_ID), Some(&writeback), project)
    else {
        panic!("Metadata edit did not preserve the anchor");
    };
    assert_eq!(rebound.source_revision(), edited.revision());
    assert_eq!(rebound.address(), anchor.address());
    assert_eq!(anchor.source_revision(), original.revision());
    assert!(matches!(
        anchor.resolve(&mut open, None, Some(&writeback), project),
        Resolution::Unresolved
    ));
    assert!(matches!(
        anchor.resolve(
            &mut open,
            Some("different app book"),
            Some(&writeback),
            project
        ),
        Resolution::Invalid
    ));
}

#[test]
fn codec_has_layout_free_values_and_rejects_malformed_evidence() {
    let projection = TextProjection::from_blocks(["Cafe\u{301}"]).unwrap();
    let doc = DocumentIdentity {
        package_member: "OPS/book.opf".into(),
        origin: DocumentOrigin::Spine {
            idref: "Foreign".into(),
        },
        resource_id: "Start".into(),
        member: "OPS/Text/Ch One.xhtml".into(),
    };
    let start = Endpoint {
        document: doc,
        text_revision: projection.revision(),
        boundary: Boundary::Text(0),
    };
    let end = Endpoint {
        boundary: Boundary::Text(5),
        ..start.clone()
    };
    let context = RecoveryContext {
        before: "Left".into(),
        after: "right\n".into(),
    };
    let revision = SourceRevision::from_digest([14; 32]);
    let value = Location::new(
        BOOK_ID,
        revision,
        range(start, end, "Cafe\u{301}"),
        context.clone(),
    )
    .unwrap();
    let bytes = value.encode().unwrap();
    let expected = Location::decode(&bytes).unwrap();
    assert_eq!(expected, value);
    assert_eq!(expected.context(), &context);
    let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["version"], 1);
    assert_eq!(wire["address"]["range"]["end"]["boundary"]["text"], 5);
    assert_eq!(wire["address"]["range"]["excerpt"], "Cafe\u{301}");
    for (pointer, invalid) in [
        ("/version", serde_json::json!(2)),
        ("/source_revision", serde_json::json!([14])),
        ("/publication", serde_json::json!("")),
        ("/address/range/end/boundary/text", serde_json::json!(0)),
        ("/address/range/end/boundary/text", serde_json::json!(-1)),
        (
            "/address/range/end/boundary/text",
            serde_json::json!(4_294_967_296_u64),
        ),
        (
            "/address/range/end/document/member",
            serde_json::json!("OPS/../other.xhtml"),
        ),
        ("/context/after", serde_json::json!("x".repeat(4097))),
    ] {
        let mut candidate = wire.clone();
        *candidate.pointer_mut(pointer).unwrap() = invalid;
        assert!(
            Location::decode(&serde_json::to_vec(&candidate).unwrap()).is_err(),
            "{pointer}"
        );
    }
    let mut unknown = wire;
    unknown["layout_row"] = 7.into();
    assert!(Location::decode(&serde_json::to_vec(&unknown).unwrap()).is_err());
}

#[test]
fn resolves_fallback_and_textless_supplementary_identity_without_path_guessing() {
    let (_dir, path) = fixture("Original", ORDER, START, MIDDLE);
    let mut open = Publication::open(&path).unwrap();
    let mut point = endpoint(&mut open, 0, 2);
    assert_eq!(point.document.package_member, "OPS/book.opf");
    assert_eq!(
        point.document.origin,
        DocumentOrigin::Spine {
            idref: "Foreign".into()
        }
    );
    assert_eq!(point.document.resource_id, "Start");
    assert_eq!(point.document.member, "OPS/Text/Ch One.xhtml");
    let valid = location(&mut open, Address::Point(point.clone()));
    assert!(matches!(
        valid.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Valid(_)
    ));
    point.document.member = "OPS/Text/ch One.xhtml".into();
    let wrong_case = location(&mut open, Address::Point(point));
    assert!(matches!(
        wrong_case.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Invalid
    ));

    assert_eq!(
        open.supplementary_document("Start"),
        Err(ReferenceProblem::Ambiguous)
    );
    let document = open.supplementary_document("image").unwrap();
    assert_eq!(
        document.origin,
        DocumentOrigin::Supplementary {
            manifest_id: "image".into()
        }
    );
    assert_eq!(document.member, "OPS/Text/diagram.svg");
    let projection = project(&mut open, &document, None).unwrap();
    let mut start = Endpoint {
        document,
        text_revision: projection.revision(),
        boundary: Boundary::DocumentStart,
    };
    let location_at_start = location(&mut open, Address::Point(start.clone()));
    assert!(matches!(
        location_at_start.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Valid(_)
    ));
    start.boundary = Boundary::Text(0);
    let invented_text_offset = location(&mut open, Address::Point(start));
    assert!(matches!(
        invented_text_offset.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Invalid
    ));
    assert!(matches!(
        location_at_start.resolve(&mut open, Some(BOOK_ID), None, |_, _, _| anyhow::bail!("Projection failed")),
        Resolution::Failed(error) if error.to_string() == "Projection failed"
    ));
}

#[test]
fn changed_text_detaches_only_after_matching_continuity_and_ambiguity_stays_unresolved() {
    let (_original, path) = fixture("Original", ORDER, START, MIDDLE);
    let (_edited, edit) = fixture("Original", ORDER, "<p>Changed</p>", MIDDLE);
    let (_repeated, repeat) = fixture("Original", ORDER, "<p>Alpha after Alpha</p>", MIDDLE);
    let (_duplicates, duplicate) = fixture("Original", &format!("{ORDER}{ORDER}"), START, MIDDLE);
    let mut open = Publication::open(&path).unwrap();
    let original = open.inspect_source().unwrap();
    let start = endpoint(&mut open, 0, 0);
    let end = endpoint(&mut open, 0, 5);
    let anchor = location(&mut open, range(start.clone(), end.clone(), "Alpha"));

    let mut changed = Publication::open(&edit).unwrap();
    assert!(matches!(
        anchor.resolve(&mut changed, Some(BOOK_ID), None, project),
        Resolution::Unresolved
    ));
    let evidence = SourceTransition::from_authorized_writeback(
        BOOK_ID,
        original,
        changed.inspect_source().unwrap(),
    );
    assert!(matches!(
        anchor.resolve(&mut changed, Some(BOOK_ID), Some(&evidence), project),
        Resolution::Invalid
    ));

    let mut repeated = Publication::open(&repeat).unwrap();
    let evidence = SourceTransition::from_authorized_writeback(
        BOOK_ID,
        original,
        repeated.inspect_source().unwrap(),
    );
    assert!(matches!(
        anchor.resolve(&mut repeated, Some(BOOK_ID), Some(&evidence), project),
        Resolution::Unresolved
    ));

    let mut ambiguous = Publication::open(&duplicate).unwrap();
    let same_revision = location(&mut ambiguous, range(start, end, "Alpha"));
    assert_eq!(
        ambiguous.spine_document(0).unwrap(),
        ambiguous.spine_document(4).unwrap()
    );
    assert!(matches!(
        same_revision.resolve(&mut ambiguous, Some(BOOK_ID), None, project),
        Resolution::Unresolved
    ));
}

#[test]
fn cross_document_range_checks_order_intervening_text_and_exact_excerpt() {
    let (_original, path) = fixture("Original", ORDER, START, MIDDLE);
    let (_edited, edit) = fixture("Original", ORDER, START, "<p>Middle changed</p>");
    let (_reordered, reorder) = fixture(
        "Original",
        r#"<itemref idref="end"/><itemref idref="Foreign"/><itemref idref="aside" linear="no"/><itemref idref="middle"/>"#,
        START,
        MIDDLE,
    );
    let (_shifted, shifted) = fixture("Original", ORDER, "<p>Before Alpha</p>", MIDDLE);
    let mut open = Publication::open(&path).unwrap();
    let original = open.inspect_source().unwrap();
    let start = endpoint(&mut open, 0, 2);
    let end = endpoint(&mut open, 3, 2);
    let excerpt = "pha\n\nMiddle\n\nOm";
    let anchor = location(&mut open, range(start.clone(), end.clone(), excerpt));
    assert!(matches!(
        anchor.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Valid(_)
    ));
    let mut missing_end = end.clone();
    missing_end.document.member = "OPS/Text/Missing.xhtml".into();
    for malformed in [
        range(end.clone(), start.clone(), excerpt),
        range(start.clone(), missing_end, excerpt),
    ] {
        let malformed = location(&mut open, malformed);
        assert!(matches!(
            malformed.resolve(&mut open, Some(BOOK_ID), None, |_, _, _| {
                panic!("A conclusively invalid range reached projection")
            }),
            Resolution::Invalid
        ));
    }
    let clipped = location(&mut open, range(start, end, "pha\n\nOm"));
    assert!(matches!(
        clipped.resolve(&mut open, Some(BOOK_ID), None, project),
        Resolution::Invalid
    ));
    for (path, detached) in [(edit, true), (reorder, false), (shifted, false)] {
        let mut current = Publication::open(&path).unwrap();
        let proof = SourceTransition::from_authorized_writeback(
            BOOK_ID,
            original,
            current.inspect_source().unwrap(),
        );
        assert!(matches!(
            (
                anchor.resolve(&mut current, Some(BOOK_ID), Some(&proof), project),
                detached
            ),
            (Resolution::Invalid, true) | (Resolution::Unresolved, false)
        ));
    }
}
