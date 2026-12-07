//! Native font roles through the Windows text system (AST-008, AST-010,
//! TYP-005, TYP-006, TYP-018). The child host starts with saved families that
//! are not installed, then shapes representative text in one of its windows
//! with the real DirectWrite text system and reports what it resolved. The
//! test checks families, weights, glyph coverage and fallback, never
//! particular glyph shapes.

use std::collections::HashMap;

use archeion::{
    appearance::Appearance,
    fonts::{installed, reader_font},
};
use domain::preferences::{DisplayFont, InterfaceFont, ReaderFont, ThemeSelection};
use gpui::{Font, FontStyle, FontWeight, TextRun, font, px};

use super::{appearance::Fixture, *};

const MISSING_INTERFACE: &str = "Archeion Removed Sans";
const MISSING_READER: &str = "Archeion Removed Book";
/// Precomposed and combining Vietnamese.
const VIETNAMESE: &str = "Tiếng Việt: Người đọc chữ Ở Ữ Ỵ ỹ, cafe\u{301}, giá 10.000₫";
const CJK: &str = "Tên sách: 日本語のテキスト";
const LATIN: &str = "Hamburgefontsiv";

/// One shaping request: the family, weight, style, size and text.
struct Shape {
    label: &'static str,
    family: &'static str,
    weight: f32,
    italic: bool,
    size: f32,
    text: &'static str,
}

const fn shape(
    label: &'static str,
    family: &'static str,
    weight: f32,
    text: &'static str,
) -> Shape {
    Shape {
        label,
        family,
        weight,
        italic: false,
        size: 16.,
        text,
    }
}

const SHAPES: [Shape; 22] = [
    shape("inter-400", ui::INTER_VARIABLE, 400., LATIN),
    shape("inter-500", ui::INTER_VARIABLE, 500., LATIN),
    shape("inter-600", ui::INTER_VARIABLE, 600., LATIN),
    shape("inter-700", ui::INTER_VARIABLE, 700., LATIN),
    Shape {
        size: 24.,
        ..shape("inter-400-150", ui::INTER_VARIABLE, 400., LATIN)
    },
    Shape {
        size: 32.,
        ..shape("inter-400-200", ui::INTER_VARIABLE, 400., LATIN)
    },
    shape("serif-400", ui::SOURCE_SERIF_4, 400., LATIN),
    shape("serif-600", ui::SOURCE_SERIF_4, 600., LATIN),
    shape("serif-700", ui::SOURCE_SERIF_4, 700., LATIN),
    shape("literata-400", ui::LITERATA, 400., LATIN),
    shape("literata-700", ui::LITERATA, 700., LATIN),
    Shape {
        italic: true,
        ..shape("literata-italic-400", ui::LITERATA, 400., LATIN)
    },
    shape("atkinson-400", ui::ATKINSON_HYPERLEGIBLE, 400., LATIN),
    shape("atkinson-700", ui::ATKINSON_HYPERLEGIBLE, 700., LATIN),
    Shape {
        italic: true,
        ..shape(
            "atkinson-italic-700",
            ui::ATKINSON_HYPERLEGIBLE,
            700.,
            LATIN,
        )
    },
    shape("inter-vietnamese", ui::INTER_VARIABLE, 400., VIETNAMESE),
    shape("inter-vietnamese-600", ui::INTER_VARIABLE, 600., VIETNAMESE),
    shape("serif-vietnamese", ui::SOURCE_SERIF_4, 400., VIETNAMESE),
    shape("literata-vietnamese", ui::LITERATA, 400., VIETNAMESE),
    Shape {
        italic: true,
        ..shape("literata-italic-vietnamese", ui::LITERATA, 400., VIETNAMESE)
    },
    shape(
        "atkinson-vietnamese",
        ui::ATKINSON_HYPERLEGIBLE,
        400.,
        VIETNAMESE,
    ),
    shape("inter-cjk", ui::INTER_VARIABLE, 400., CJK),
];

/// Runs in the child host: the shown font roles and the shaping results,
/// one `key=value` line each.
pub(super) fn report(cx: &mut App) -> String {
    let Ok(services) = &cx.global::<Host>().services else {
        panic!("preferences are loaded");
    };
    let saved = services.preferences.clone();
    let appearance = cx.global::<Appearance>().fonts().clone();
    let reader = reader_font(&saved, installed);
    let theme = cx.global::<ui::Theme>().clone();
    let mut lines = vec![
        format!("interface={}", appearance.interface.family),
        format!("interface-unavailable={}", appearance.interface.unavailable),
        format!("display={}", appearance.display.family),
        format!("display-unavailable={}", appearance.display.unavailable),
        format!("monospace={}", appearance.monospace),
        format!("reader={}", reader.family),
        format!("reader-unavailable={}", reader.unavailable),
        format!("theme-interface={}", theme.interface),
        format!("theme-display={}", theme.display),
    ];
    let window = *cx.global::<Host>().windows.values().next().unwrap();
    window
        .update(cx, |_, window, _| {
            let text_system = window.text_system();
            for shape in &SHAPES {
                let font = Font {
                    weight: FontWeight(shape.weight),
                    style: if shape.italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    },
                    ..font(shape.family)
                };
                let primary = text_system.resolve_font(&font);
                let resolved = text_system
                    .get_font_for_id(primary)
                    .map_or_else(|| "?".into(), |font| font.family.to_string());
                let layout = text_system.layout_line(
                    shape.text,
                    px(shape.size),
                    &[TextRun {
                        len: shape.text.len(),
                        font,
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                let glyphs = layout
                    .runs
                    .iter()
                    .flat_map(|run| run.glyphs.iter().map(move |glyph| (run.font_id, glyph)));
                let (mut own, mut fallback, mut missing) = (0, 0, 0);
                for (font_id, glyph) in glyphs {
                    if glyph.id.0 == 0 {
                        missing += 1;
                    } else if font_id == primary {
                        own += 1;
                    } else {
                        fallback += 1;
                    }
                }
                lines.push(format!(
                    "{}=family:{resolved};own:{own};fallback:{fallback};missing:{missing};width:{}",
                    shape.label,
                    f32::from(layout.width)
                ));
            }
        })
        .unwrap();
    lines.join("\n")
}

struct Shaped {
    family: String,
    own: usize,
    fallback: usize,
    missing: usize,
    width: f32,
}

fn shaped(report: &HashMap<&str, &str>, label: &str) -> Shaped {
    let fields: HashMap<&str, &str> = report[label]
        .split(';')
        .map(|field| field.split_once(':').unwrap())
        .collect();
    let count = |name| fields[name].parse().unwrap();
    Shaped {
        family: fields["family"].into(),
        own: count("own"),
        fallback: count("fallback"),
        missing: count("missing"),
        width: fields["width"].parse().unwrap(),
    }
}

#[test]
fn bundled_and_installed_font_roles_resolve_with_weights_coverage_and_fallback() {
    let fixture = Fixture::new("dark", ThemeSelection::System);
    let store = PreferencesStore::open(fixture.path(), Installation::Development).unwrap();
    for change in [
        PreferenceChange::InterfaceFont(InterfaceFont::Installed(MISSING_INTERFACE.into())),
        PreferenceChange::DisplayFont(DisplayFont::Installed("Georgia".into())),
        PreferenceChange::ReaderFont(ReaderFont::Installed(MISSING_READER.into())),
    ] {
        store.update(change).unwrap();
    }
    let identity = format!("com.archeion.native.test.fonts.{}", std::process::id());
    let mut process = Process::spawn(fixture.path(), &identity);
    let manager = wait_for("Archive Manager", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    let outcome = fixture.outcome("fonts");
    let report: HashMap<&str, &str> = outcome
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .collect();

    // A missing saved family shows the role default and stays identifiable;
    // an installed one is used. Georgia and Palatino Linotype ship with
    // Windows.
    assert_eq!(report["interface"], "Inter Variable Text");
    assert_eq!(report["interface-unavailable"], "true");
    assert_eq!(report["display"], "Georgia");
    assert_eq!(report["display-unavailable"], "false");
    assert_eq!(report["theme-interface"], "Inter Variable Text");
    assert_eq!(report["theme-display"], "Georgia");
    assert_eq!(report["reader"], "Palatino Linotype");
    assert_eq!(report["reader-unavailable"], "true");
    assert!(
        ["Cascadia Mono", "Consolas"].contains(&report["monospace"]),
        "{}",
        report["monospace"]
    );
    // The saved choices are kept.
    let saved = store.read().unwrap();
    assert_eq!(
        saved.interface_font,
        InterfaceFont::Installed(MISSING_INTERFACE.into())
    );
    assert_eq!(
        saved.reader_font,
        ReaderFont::Installed(MISSING_READER.into())
    );

    // Each bundled face loads under its own family, never a Windows
    // substitute, and draws its text without other faces.
    let labels: Vec<&str> = SHAPES.iter().map(|shape| shape.label).collect();
    for label in &labels {
        let shown = shaped(&report, label);
        let family = SHAPES
            .iter()
            .find(|shape| shape.label == *label)
            .unwrap()
            .family;
        assert_eq!(shown.family, family, "{label} loaded another face");
        assert_eq!(shown.missing, 0, "{label} drew a missing glyph");
        assert!(shown.own > 0, "{label} drew nothing in its own face");
        let unsupported = matches!(*label, "atkinson-vietnamese" | "inter-cjk");
        assert_eq!(
            shown.fallback > 0,
            unsupported,
            "{label}: only characters the face lacks use the Windows fallback"
        );
    }

    // Variable weights are real instances: each heavier weight is wider, which
    // a regular face with synthetic bold does not produce at 500.
    for weights in [
        &["inter-400", "inter-500", "inter-600", "inter-700"][..],
        &["serif-400", "serif-600", "serif-700"],
        &["literata-400", "literata-700"],
        &["atkinson-400", "atkinson-700"],
    ] {
        let widths: Vec<f32> = weights
            .iter()
            .map(|label| shaped(&report, label).width)
            .collect();
        assert!(
            widths.windows(2).all(|pair| pair[0] < pair[1]),
            "{weights:?}: {widths:?}"
        );
    }
    assert_ne!(
        shaped(&report, "literata-italic-400").width,
        shaped(&report, "literata-400").width,
        "Literata italic uses its own face"
    );

    // Larger text sizes from Windows text scaling keep the face and scale its
    // layout proportionally.
    let base = shaped(&report, "inter-400").width;
    for (label, factor) in [("inter-400-150", 1.5), ("inter-400-200", 2.0)] {
        let ratio = shaped(&report, label).width / base;
        assert!((ratio - factor).abs() < 0.02 * factor, "{label}: {ratio}");
    }

    close(manager);
    assert!(process.exit().success());
}
