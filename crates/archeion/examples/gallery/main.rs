//! Component gallery: the shared `ui` controls, assets, states and motion,
//! composed with mock data so each can be seen and tried in one window. It is
//! a review tool, not a product surface: nothing here reads or writes user
//! data, preferences or archives.
//!
//! Run it with `just gallery` or `cargo run --locked -p archeion --example gallery`.

#[cfg(windows)]
mod app;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The component gallery requires Windows.");
}
