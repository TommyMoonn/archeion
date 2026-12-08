// path: crates/ui/src/example.rs
// Each `// reject: <rule>` marks a line the check must report; every other line must pass.

const GLYPH: &str = "busy/loader-circle.svg"; // reject: indicator-glyph

fn spinner(bounds: Bounds<Pixels>, angle: f32) -> TransformationMatrix {
    TransformationMatrix::unit().rotate(radians(angle)) // reject: indicator-turn
}

fn busy_button(button: Div) -> Div {
    button
        .role(Role::ProgressIndicator) // reject: indicator-role
        .a11y_synthetic_children(|tree| tree.parent_node().set_busy()) // reject: indicator-busy
}

fn compact(element: Div, focus: &FocusHandle, theme: &Theme, modality: &FocusModality) -> AnyElement {
    let shown = loading(element, focus, true, "Saving".into(), theme, modality); // reject: indicator-embed
    let again = crate::loading(shown, focus, true, "Saving".into(), theme, modality); // reject: indicator-embed
    // A method or module of the same name is not the indicator.
    let owner = modality.loading();
    let root = loading::track(modality, root);
    again
}

fn loading(element: Div) -> Div {
    element
}

// Comments may name rotate, set_busy, ProgressIndicator and "loader-circle".

#[cfg(test)]
mod tests {
    fn probe(tree: &mut Tree) {
        tree.parent_node().set_busy();
    }
}
