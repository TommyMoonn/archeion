// path: crates/ui/src/loading.rs
// The shared indicator owns its glyph, turning and busy state.

const GLYPH_PATH: &str = "busy/loader-circle.svg";

fn indicator(owner: &FocusHandle, name: SharedString, angle: f32) -> Stateful<Div> {
    let rotation = TransformationMatrix::unit().rotate(radians(angle));
    div()
        .id("loading-indicator")
        .role(Role::ProgressIndicator)
        .aria_label(name)
        .a11y_synthetic_children(|tree| tree.parent_node().set_busy())
}

pub fn loading(element: AnyElement, pending: bool) -> AnyElement {
    loading(element, pending)
}
