//! Native feature views and window roots.

use gpui::{Context, IntoElement, ParentElement, Render, Window, div};

/// The initial native workspace window.
pub struct Workspace;

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Archeion")
    }
}
