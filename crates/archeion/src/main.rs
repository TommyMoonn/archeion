use gpui::{App, AppContext, WindowOptions};
use std::{cell::Cell, process::ExitCode, rc::Rc};

fn main() -> ExitCode {
    let started = Rc::new(Cell::new(false));
    let window_started = Rc::clone(&started);
    gpui_platform::application().run(move |cx: &mut App| {
        match cx.open_window(WindowOptions::default(), |window, cx| {
            window.set_window_title("Archeion");
            cx.new(|_| views::Workspace)
        }) {
            Ok(_) => {
                window_started.set(true);
                cx.activate(true);
            }
            Err(error) => {
                eprintln!("Could not open Archeion: {error:#}");
                cx.quit();
            }
        }
    });
    if started.get() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
