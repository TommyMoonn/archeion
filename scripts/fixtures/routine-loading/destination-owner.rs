// path: crates/views/src/example.rs
// A destination that owns its wait calls the shared indicator and describes it accessibly.

fn library(element: AnyElement, focus: &FocusHandle, pending: bool, theme: &Theme, modality: &FocusModality) -> AnyElement {
    ui::loading(element, focus, pending, "Loading library".into(), theme, modality).into_any_element()
}

fn spinner() -> Svg {
    svg().path("busy/loader-circle.svg") // reject: indicator-glyph
}
