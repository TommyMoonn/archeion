// path: crates/views/src/example.rs
// Each `// reject: <rule>` marks a line the check must report; every other line must pass.

const BUSY: &str = "Loading…"; // reject: routine-copy
static SHARED: &str = "Fetching data..."; // reject: routine-copy

fn render(theme: &Theme, name: &str, count: usize) -> impl IntoElement {
    div()
        .child("Loading books...") // reject: routine-copy
        .child("Loading") // reject: routine-copy
        .child("loading library") // reject: routine-copy
        .child("Opening Archeion") // reject: routine-copy
        .child("Preparing your library") // reject: routine-copy
        .child("Retrieving covers") // reject: routine-copy
        .child("Initialising") // reject: routine-copy
        .child("Still loading") // reject: routine-copy
        .child("Getting ready") // reject: routine-copy
        .child("Please wait") // reject: routine-copy
        .child("Checking your archive, please wait") // reject: routine-copy
        .child("Just a moment") // reject: routine-copy
        .child("Saving window settings…") // reject: routine-copy
        .child("Loading.") // reject: routine-copy
        .child("Loading...") // reject: routine-copy
        .child("Saving window settings\u{2026}") // reject: routine-copy
        .child(r#"Scanning archive..."#) // reject: routine-copy
        .child(format!("Loading {name}")) // reject: routine-copy
        .child(format!("{} loading", name)) // reject: routine-copy
        .child(SharedString::from("Fetching")) // reject: routine-copy
        .child(if count == 0 { "Opening" } else { "Open" }) // reject: routine-copy
        .child(
            // Formatting may split a call across lines.
            "Preparing", // reject: routine-copy
        )
        // Real action labels and factual results stay allowed.
        .child("Open")
        .child("Open book")
        .child("Open with…")
        .child("Settings…")
        .child("Reading settings…")
        .child("Spacing…")
        .child("Typesetting…")
        .child("Writing mode…")
        .child("Indexing options…")
        .child("Loading.svg")
        .child("Couldn't open the archive")
        .child("Failed while opening the archive. Check the folder and try again.")
        .child("No books in this archive")
        .child("Reading progress")
        .child(format!("{count} books"))
        // Identifiers, paths and keys are not prose.
        .id("loading-indicator")
        .key_context("opening_menu")
        .child(svg().path("busy/loading.svg"))
}

fn names(region: Div, name: &str) -> Div {
    // Accessible names may describe the wait.
    region
        .aria_label("Loading library")
        .aria_label(format!("Opening {name}"))
        .aria_label(if name.is_empty() { "Loading" } else { "Opening book" })
        .aria_description("Preparing the archive. Please wait.")
        .aria_label /* a comment never hides the callee */ ("Loading books")
}

fn local_loading(&self) -> Div {
    // Only ui::loading's name argument is accessible; a local `loading` renders its text.
    self.loading("Loading books") // reject: routine-copy
}

struct Probe {
    #[cfg(test)]
    probe: u8,
    visible: bool,
}

enum Phase {
    #[cfg(test)]
    Probe(u8),
    Ready,
}

impl Probe {
    // A test-only field or variant does not exclude the item after it.
    fn label(&self) -> Div {
        div().child("Loading…") // reject: routine-copy
    }

    fn arm(phase: Phase) -> Div {
        match phase {
            #[cfg(test)]
            Phase::Probe(_) => div(),
            Phase::Ready => {
                div().child("Loading…") // reject: routine-copy
            }
        }
    }
}

struct Last {
    #[cfg(test)]
    probe: u8
}

impl Last {
    fn label(&self) -> Div {
        div().child("Loading…") // reject: routine-copy
    }
}

fn logs(path: &Path) {
    // Logs and diagnostics may name the work.
    eprintln!("Loading preferences from {}", path.display());
    let value = read(path).expect("Opening the preference store must succeed");
    if value.is_none() {
        panic!("Fetching a committed record failed");
    }
    unreachable!("Preparing an archive that is already open")
}

fn progress(theme: &Theme) -> impl IntoElement {
    // An operation's stage and measured value describe actual long-running work.
    ui::operation(
        Operation {
            id: "import",
            name: "Importing books".into(),
            progress: Progress::Measured { done: 3, total: 10, text: "Importing 3 of 10…".into() },
            stage: Stage::Running("Downloading dictionary…".into()),
        },
        vec![],
        theme,
    );
    // Routine filler stays prohibited even there.
    Stage::Running("Loading…".into()); // reject: routine-copy
    Stage::Running("Loading...".into()); // reject: routine-copy
    Stage::Settled(Tone::Success, "Downloading…".into()) // reject: routine-copy
}

#[cfg(test)]
mod tests {
    // Test fixtures may use any wording.
    fn shows() {
        div().child("Loading books...").child(Stage::Running("Please wait".into()));
    }
}

#[test]
fn inline_test() {
    div().child("Opening Archeion");
}

fn validated(test: bool) -> bool {
    // A call that passes `test` is not a test attribute.
    validate(test)
}

fn after_validated() -> Div {
    div().child("Loading…") // reject: routine-copy
}

#[doc(test)]
fn other_attribute() -> Div {
    div().child("Loading…") // reject: routine-copy
}

fn runtime_cfg() -> Div {
    // The `cfg!` macro is an expression, not an attribute on the next item.
    if cfg!(test) {
        div().child("Loading…") // reject: routine-copy
    } else {
        div()
    }
}

#[cfg(not(test))]
fn production() -> &'static str {
    "Loading" // reject: routine-copy
}

fn after_tests(c: char) -> bool {
    // Character literals and lifetimes do not open strings.
    c == '"' || c == '\'' || c == '\u{2026}' || c == '\\'
}

fn after_chars<'a>(value: &'a str) -> Div {
    div().child("Loading") // reject: routine-copy
}
