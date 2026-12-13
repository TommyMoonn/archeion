//! Foundations and icons: brand artwork, color roles, type roles, bundled
//! fonts, shared geometry and every icon role.

use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, IntoElement, ParentElement, Rems, Rgba,
    SharedString, Styled, Window, div, px,
};
use ui::{
    ControlSize, DisplayRole, IconFamily, IconRole, ReaderChromeRole, Theme, ToneColors, TypeRole,
    TypeStyle, Typography, layout,
};

use super::{Gallery, Look, PaletteChoice, block, caption, row};

const PANGRAM: &str = "The quick brown fox jumps over the lazy dog. 0123456789";

impl Gallery {
    pub(super) fn foundations(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(brand(theme, window))
            .child(palette(theme))
            .child(typography(theme, window))
            .child(fonts(theme))
            .child(geometry(theme))
            .into_any_element()
    }

    pub(super) fn icons(&mut self, theme: &Theme, _cx: &mut Context<Self>) -> AnyElement {
        let c = &theme.colors;
        let grid = IconRole::ALL.iter().map(|&role| {
            div()
                .w(px(124.))
                .flex()
                .flex_col()
                .items_center()
                .gap_1p5()
                .py_2()
                .rounded(layout::radius::CONTROL)
                .border_1()
                .border_color(c.divider)
                .child(ui::icon(role, theme).size(ControlSize::Prominent.glyph()))
                .child(caption(format!("{role:?}"), theme))
        });
        let sizes = ControlSize::ALL.map(|size| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(size.icon_slot())
                        .border_1()
                        .border_color(c.divider)
                        .child(ui::icon(IconRole::Bookmark, theme).size(size.glyph())),
                )
                .child(caption(
                    format!(
                        "{size:?}: {} px glyph in a {} px slot",
                        reference(size.glyph()),
                        reference(size.icon_slot())
                    ),
                    theme,
                ))
        });
        let families = IconFamily::ALL.map(|family| Theme {
            icons: family,
            ..theme.clone()
        });
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .pb_1()
            .border_b_1()
            .border_color(c.divider)
            .child(div().w(px(150.)).child(caption("Role", theme)))
            .children(
                families
                    .iter()
                    .map(|family| div().w(px(110.)).child(caption(family.icons.name(), theme))),
            );
        let compare = IconRole::ALL.iter().map(|&role| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .child(div().w(px(150.)).child(caption(format!("{role:?}"), theme)))
                .children(families.iter().map(move |family| {
                    div()
                        .w(px(110.))
                        .child(ui::icon(role, family).size(ControlSize::Prominent.glyph()))
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                block(
                    "icons-family",
                    "Selected family",
                    "Feature code names a role, never a file. Change the family in the toolbar; a role a family lacks falls back to Lucide. Every hit area stays the same in every family.",
                    theme,
                )
                .child(row(theme).gap_2().children(grid)),
            )
            .child(
                block(
                    "icons-sizes",
                    "Glyph sizes",
                    "Each control size reserves a square slot, whatever the glyph's shape.",
                    theme,
                )
                .child(div().flex().flex_col().gap_2().children(sizes)),
            )
            .child(
                block(
                    "icons-compare",
                    "All families",
                    "Every role in every bundled family, for comparing weight, optical size and meaning side by side.",
                    theme,
                )
                .child(div().flex().flex_col().child(header).children(compare)),
            )
            .into_any_element()
    }
}

/// A rem length in reference logical pixels.
fn reference(length: Rems) -> f32 {
    length.0 * 16.
}

fn brand(theme: &Theme, window: &Window) -> impl IntoElement {
    let c = &theme.colors;
    let variant = |palette: PaletteChoice, label: &'static str| {
        let shown = Look {
            palette,
            ..Look::default()
        }
        .theme();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .p_4()
            .rounded(layout::radius::CARD)
            .border_1()
            .border_color(c.divider)
            .bg(shown.colors.canvas)
            .child(ui::logo(layout::ABOUT_LOGO, &shown, window))
            .child(
                div()
                    .typography(TypeRole::Caption.style(), &shown)
                    .text_color(shown.colors.muted)
                    .child(label),
            )
    };
    block(
        "brand",
        "Brand",
        "The logo follows the palette's base. About and Archive Manager show it beside the product name, which stays text in the Display role. The window icon is the embedded application icon.",
        theme,
    )
    .child(
        row(theme)
            .gap(px(32.))
            .items_end()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .child(ui::logo(layout::ABOUT_LOGO, theme, window))
                    .child(
                        div()
                            .typography(TypeRole::PageTitle.style(), theme)
                            .child("Archeion"),
                    )
                    .child(caption("About: 64 px logo", theme)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .child(ui::logo(layout::ARCHIVE_MANAGER_LOGO, theme, window))
                    .child(
                        div()
                            .typography(TypeRole::PageTitle.style(), theme)
                            .child("Archeion"),
                    )
                    .child(caption("Archive Manager: 68 px logo", theme)),
            )
            .child(variant(PaletteChoice::Dark, "Dark variant"))
            .child(variant(PaletteChoice::Light, "Light variant")),
    )
}

fn hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    let rgb = format!(
        "#{:02X}{:02X}{:02X}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    );
    if rgba.a >= 0.999 {
        rgb
    } else {
        format!("{rgb} at {:.0}%", rgba.a * 100.)
    }
}

fn swatch(name: &'static str, color: Hsla, theme: &Theme) -> Div {
    let c = &theme.colors;
    div()
        .w(px(236.))
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_none()
                .size(px(32.))
                .rounded(layout::radius::SMALL)
                .border_1()
                .border_color(c.line)
                .bg(color),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().typography(TypeRole::Meta.style(), theme).child(name))
                .child(caption(hex(color), theme).tabular_figures()),
        )
}

fn palette(theme: &Theme) -> impl IntoElement {
    let c = &theme.colors;
    let roles: [(&'static str, Hsla); 33] = [
        ("canvas", c.canvas),
        ("text", c.text),
        ("text_strong", c.text_strong),
        ("muted", c.muted),
        ("focus", c.focus),
        ("line", c.line),
        ("quiet_line", c.quiet_line),
        ("hover", c.hover),
        ("pressed", c.pressed),
        ("selected", c.selected),
        ("selected_text", c.selected_text),
        ("accent", c.accent),
        ("accent_strong", c.accent_strong),
        ("accent_pressed", c.accent_pressed),
        ("accent_soft", c.accent_soft),
        ("accent_border", c.accent_border),
        ("on_accent", c.on_accent),
        ("danger", c.danger),
        ("danger_strong", c.danger_strong),
        ("danger_pressed", c.danger_pressed),
        ("on_danger", c.on_danger),
        ("surface", c.surface),
        ("error", c.error),
        ("track", c.track),
        ("raised", c.raised),
        ("raised_text", c.raised_text),
        ("divider", c.divider),
        ("popup", c.popup),
        ("dialog", c.dialog),
        ("box_line", c.box_line),
        ("box_fill", c.box_fill),
        ("disabled", c.disabled),
        ("contrast", if c.contrast { c.text } else { c.canvas }),
    ];
    let tone = |name: &'static str, colors: ToneColors| {
        div()
            .w(px(236.))
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded(layout::radius::CONTROL)
            .border_1()
            .border_color(colors.line)
            .bg(colors.fill)
            .child(
                div()
                    .typography(TypeRole::ControlLabel.style(), theme)
                    .text_color(colors.text)
                    .child(name),
            )
            .child(caption(
                format!(
                    "text {}\nfill {}\nline {}",
                    hex(colors.text),
                    hex(colors.fill),
                    hex(colors.line)
                ),
                theme,
            ))
    };
    block(
        "palette",
        "Color roles",
        "The roles shared controls paint, resolved for the selected theme. The last swatch is filled with text color while a contrast theme supplies the colors. Status tones pair color with a glyph and wording.",
        theme,
    )
    .child(
        row(theme)
            .gap_3()
            .children(roles.map(|(name, color)| swatch(name, color, theme))),
    )
    .child(
        row(theme)
            .gap_3()
            .child(tone("Information", c.info))
            .child(tone("Success", c.success))
            .child(tone("Warning", c.warning))
            .child(tone("Failure", c.failure)),
    )
}

fn weight(weight: FontWeight) -> &'static str {
    match weight.0 {
        w if w >= 600. => "semibold",
        w if w >= 500. => "medium",
        _ => "regular",
    }
}

fn describe(style: TypeStyle, theme: &Theme) -> String {
    format!(
        "{:.0} px, line {:.2}, {}, {}",
        reference(style.size),
        style.line_height,
        weight(style.weight),
        style.font.family(theme)
    )
}

fn specimen(name: String, style: TypeStyle, sample: &'static str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap_x_6()
        .gap_y_1()
        .py_2()
        .border_b_1()
        .border_color(theme.colors.divider)
        .child(
            div()
                .w(px(250.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .typography(TypeRole::Meta.style(), theme)
                        .text_color(theme.colors.text_strong)
                        .child(name),
                )
                .child(caption(describe(style, theme), theme)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(280.))
                .typography(style, theme)
                .child(sample),
        )
}

fn typography(theme: &Theme, window: &Window) -> impl IntoElement {
    let measure = TypeRole::Body.style().measure(theme, window).map_or_else(
        || "unavailable".to_string(),
        |width| format!("{:.0} px", f32::from(width)),
    );
    let sample = |role: TypeRole| match role {
        TypeRole::Code => "archive.json  sha256:9f2c…  Ctrl+Shift+F",
        TypeRole::ApplicationTitle => "Archeion",
        TypeRole::ControlLabel => "Choose folder",
        _ => PANGRAM,
    };
    block(
        "typography",
        "Type roles",
        "Application roles in rems, so the Windows text scale enlarges them; density never changes them. Display headings size to 5% of their own region within their bounds.",
        theme,
    )
    .child(
        div().flex().flex_col().children(
            TypeRole::ALL
                .map(|role| specimen(format!("{role:?}"), role.style(), sample(role), theme)),
        ),
    )
    .child(caption(
        format!("Body measure (65 ch at the current size): {measure}"),
        theme,
    ))
    .child(
        div().flex().flex_col().children(
            [480., 800., 1200.]
                .into_iter()
                .flat_map(|width| {
                    DisplayRole::ALL.map(move |role| (width, role))
                })
                .map(|(width, role)| {
                    specimen(
                        format!("Display {role:?} in {width:.0} px"),
                        role.style(px(width)),
                        "Reading room",
                        theme,
                    )
                }),
        ),
    )
    .child(
        div().flex().flex_col().children(ReaderChromeRole::ALL.map(|role| {
            specimen(
                format!("Reader chrome {role:?}"),
                role.style(),
                "Chapter 12 of 40 · 31% read",
                theme,
            )
        })),
    )
}

fn fonts(theme: &Theme) -> impl IntoElement {
    let c = &theme.colors;
    let families: [(&'static str, &'static str); 5] = [
        (ui::INTER_VARIABLE, "Interface default (bundled)"),
        (ui::SOURCE_SERIF_4, "Display default (bundled)"),
        (ui::LITERATA, "Reader typeface (bundled)"),
        (ui::ATKINSON_HYPERLEGIBLE, "Reader typeface (bundled)"),
        ("Consolas", "Monospace (installed with Windows)"),
    ];
    block(
        "fonts",
        "Fonts",
        "Bundled families are embedded and registered before the first window. Each sample shows regular, italic and semibold so missing faces stand out.",
        theme,
    )
    .children(families.map(|(family, role)| {
        let sample = |styled: Div| {
            styled
                .font_family(family)
                .text_size(px(18.))
                .child(PANGRAM)
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .border_b_1()
            .border_color(c.divider)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .typography(TypeRole::Meta.style(), theme)
                            .text_color(c.text_strong)
                            .child(family),
                    )
                    .child(caption(role, theme)),
            )
            .child(sample(div()))
            .child(sample(div().italic()))
            .child(sample(div().font_weight(FontWeight::SEMIBOLD)))
    }))
}

fn geometry(theme: &Theme) -> impl IntoElement {
    let c = &theme.colors;
    let sizes = ControlSize::ALL.map(|size| {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(size.height())
                    .px_3()
                    .gap_2()
                    .rounded(layout::radius::CONTROL)
                    .border_1()
                    .border_color(c.line)
                    .child(ui::icon(IconRole::Folder, theme).size(size.glyph()))
                    .child(
                        div()
                            .typography(TypeRole::ControlLabel.style(), theme)
                            .child("Label"),
                    ),
            )
            .child(caption(
                format!("{size:?}: {} px high", reference(size.height())),
                theme,
            ))
    });
    let radii: [(&'static str, Rems); 6] = [
        ("SMALL", layout::radius::SMALL),
        ("SEGMENT", layout::radius::SEGMENT),
        ("CONTROL", layout::radius::CONTROL),
        ("MENU", layout::radius::MENU),
        ("DIALOG", layout::radius::DIALOG),
        ("CARD", layout::radius::CARD),
    ];
    let radii = radii.map(|(name, radius)| {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(64.))
                    .rounded(radius)
                    .border_1()
                    .border_color(c.line)
                    .bg(c.raised),
            )
            .child(caption(format!("{name}: {} px", reference(radius)), theme))
    });
    let density = theme.density;
    let facts = [
        format!(
            "{density:?} density: content inset {} px, control gap {} px",
            reference(density.content_inset()),
            reference(density.control_gap())
        ),
        format!(
            "Border {} px. Dialog padding {} px. Overlay inset {} px.",
            f32::from(layout::BORDER),
            reference(layout::DIALOG_PADDING),
            reference(layout::OVERLAY_INSET)
        ),
        format!(
            "Sidebar {} px ({}–{} px, narrow {} px, collapsed {} px). Book Details {} px ({}–{} px), docks from {} px.",
            f32::from(layout::SIDEBAR_WIDTH),
            f32::from(*layout::SIDEBAR_WIDTHS.start()),
            f32::from(*layout::SIDEBAR_WIDTHS.end()),
            f32::from(layout::SIDEBAR_NARROW_WIDTH),
            reference(layout::SIDEBAR_COLLAPSED_WIDTH),
            f32::from(layout::DETAILS_WIDTH),
            f32::from(*layout::DETAILS_WIDTHS.start()),
            f32::from(*layout::DETAILS_WIDTHS.end()),
            reference(layout::DETAILS_DOCK_WIDTH)
        ),
    ];
    block(
        "geometry",
        "Geometry",
        "Control heights, corner radii and spacing roles. Lengths are in reference pixels at 100% text size and grow with the Windows text scale.",
        theme,
    )
    .child(row(theme).gap_6().items_start().children(sizes))
    .child(row(theme).gap_6().items_start().children(radii))
    .children(facts.map(|fact| caption(SharedString::from(fact), theme)))
}
