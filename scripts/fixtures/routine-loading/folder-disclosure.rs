// path: crates/views/src/library/tree.rs
fn disclosure(progress: f32) {
    let label = "Folders";
    gpui::Transformation::rotate(gpui::radians(
        progress * std::f32::consts::FRAC_PI_2,
    ));
    gpui::Transformation::rotate(gpui::radians(progress * std::f32::consts::TAU)); // reject: indicator-turn
}
