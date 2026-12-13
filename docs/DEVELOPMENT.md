# Archeion development guide

> [!IMPORTANT]
> All of the documentation here are written by LLMs.

Use this guide to run the native GPUI workspace or build local installers
for the Tauri reference. The root [README](../README.md) describes the product. The
[maintainer documentation index](README.md) links to the other engineering guides.

## Native GPUI workspace

Build the native workspace on Windows x64 with the `x86_64-pc-windows-msvc`
Rust host and target. The root `rust-toolchain.toml` selects Rust 1.100.0
with Cargo, rustfmt, and Clippy. Install Rust through rustup and prepare the
selected toolchain from the repository root.

```powershell
rustup toolchain install 1.100.0-x86_64-pc-windows-msvc --profile minimal --component rustfmt --component clippy --target x86_64-pc-windows-msvc
```

Install the **Desktop development with C++** workload with the MSVC x64
compiler and linker and a Windows SDK, including its resource compiler
(`rc.exe`) and HLSL compiler (`fxc.exe`). The pinned GPUI Windows build uses
`fxc.exe` to compile shaders for release. If SDK discovery fails, set
`GPUI_FXC_PATH` to the full path to the x64 `fxc.exe`. The workspace was
verified with Visual Studio 2022 Build Tools, MSVC 14.44.35207, and Windows
SDK 10.0.26100.0. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)

Install PowerShell 7 and make `pwsh.exe` available on `PATH`. The recipes
were verified with PowerShell 7.7.0.
[PowerShell 7 installation](https://learn.microsoft.com/en-us/powershell/scripting/install/install-powershell-on-windows)

Use **just 1.59.0**. Download the `x86_64-pc-windows-msvc` ZIP from the
release, compare its SHA-256 with the release's checksum, then extract
`just.exe` to a tools folder and put that folder on `PATH`. Confirm the
installation with `just --version`. Keep the archive and its checksum in
your local tool cache if you need to reinstall without a download.
[just 1.59.0 Windows release](https://github.com/casey/just/releases/tag/1.59.0)

Native build outputs default to the root `target/`. The legacy Tauri reference
and supplied Reader spike have their own Cargo workspaces, lockfiles, toolchain
files, and build output directories. Use the commands below for GPUI work.

| Command                 | Purpose                                                                                |
| ----------------------- | -------------------------------------------------------------------------------------- |
| `just` or `just --list` | List recipes.                                                                          |
| `just run`              | Build and launch the native application with optimized interactive rendering.                           |
| `just gallery`          | Open the optimized shared `ui` component gallery with mock data.                                 |
| `just build`            | Build the native workspace.                                                            |
| `just build-release`    | Build the optimized Windows x64 executable.                                            |
| `just fmt`              | Format the native workspace.                                                           |
| `just fmt-check`        | Check formatting without writing changes.                                              |
| `just check`            | Check compilation of all native targets, including the interactive host suite.         |
| `just lint`             | Run Clippy for all native targets and the interactive host suite; fail on warnings.    |
| `just test`             | Run the non-interactive native workspace tests.                                        |
| `just verify`           | Run the routine native gate used by CI. It opens no windows.                           |
| `just verify-offline`   | Run the same routine gate offline with prepared tools and frozen Cargo resolution.     |
| `just smoke`            | Run the real-window process, activation and shutdown smoke. Needs an isolated session. |
| `just test-native`      | Run the real-window native integration suite. Needs an isolated session.               |

Interactive runs use Cargo's `interactive` profile (optimization level 2,
debug assertions, and line-table debug information), with output under
`target/interactive/`. The first build is longer than a normal debug build;
subsequent runs reuse its artifacts. Ordinary checks and tests keep the dev
profile. For representative performance measurements, use release builds.

The equivalent direct command is `pwsh -NoProfile -File scripts/verify-native.ps1`.
Both use the root toolchain and the Windows x64 target with the same Cargo
features and locked dependency resolution.

### Workspace utilities

| Command | Purpose |
| --- | --- |
| `just zip` | Export the filtered workspace, including local plans and reference assets. |
| `just zip-repo` | Export committed source only. |
| `just apply --dry-run` | Preview a changed-files ZIP import; omit `--dry-run` to apply. |
| `just review --files` | Review working-tree changes and list individual paths. |
| `just package task-name` | Package current changes; the name defaults to `changes`. |
| `just restore --dry-run` | Preview restoring an import backup. |
| `just clean --dry-run` | Preview generated-output cleanup. Add `--rust` to include native and legacy Rust build caches. |

These recipes forward arguments to the existing [project scripts](../scripts/README.md).
Offline preparation remains separate from the recipes; `just verify-offline` uses
already prepared inputs.

### Routine and interactive verification

`just test`, `just verify`, `just verify-offline` and a plain
`cargo test --locked --workspace` are routine. They open no windows, never take
foreground focus or inject input, and can run while you use the machine.

Choose checks from what a change touches and what it could break:

- For an ordinary change, run the affected packages' tests, such as
  `cargo test --locked -p domain --test archive_scan`, with
  `cargo fmt --all --check` and Clippy for the changed packages. Add
  `cargo clippy --locked -p archeion --all-targets --features native-tests -- -D warnings`
  when the change touches the host or its real-window tests.
- Run `just verify` when integrating a branch, and for changes to the
  workspace graph, toolchain, lockfile, Cargo features, or this verification
  script. CI runs it on every pull request.
- Run `just smoke` or `just test-native` only when a change needs evidence
  that only a real Windows process can give, and only in an isolated session
  as described below. Otherwise CI provides that evidence.

A passing result stays valid until the code it covers changes. Reviews reuse
the implementation's results instead of repeating them, and a correction
reruns only the checks it affects.

Routine tests use GPUI's in-memory test platform for keyboard dispatch,
focus, and controlled archive work. The real-window
tests live in the `archeion` binary's `host::tests` module and compile only
with the `native-tests` feature. Routine verification lints that target.

- `just smoke` verifies single-instance election, external EPUB activation,
  and shutdown.
- `just test-native` runs the few behaviors only a real Windows process can
  show: startup routing from saved archives, live refresh from a real folder
  watch, closing the last window without abandoning a pending preference
  write, and Main window placement recovery across show states. With a second
  monitor it also moves Main across monitors, and across DPI when their
  scales differ. The test reports which of these it exercised. CI runners
  have one monitor, so CI does not verify cross-monitor or DPI-change
  placement.

Every real-window test launches the production host in its own process and
drives it through UI Automation and window messages. Do not add tests that
compose a stand-in window from shared controls; test controls and views with
GPUI's in-memory platform instead. The CI Windows job runs smoke and native
integration and requires passing results from both.

Use an isolated interactive Windows desktop, such as the CI runner or a
dedicated VM, with a resolution of at least 1920×1080. The suites open and
activate windows. Keep them off your working desktop. Each case uses
disposable preferences and instance identities.

To run one real-window case in an isolated session, enable the feature and use the exact test name.

```powershell
cargo test --locked --release -p archeion --bin archeion --features native-tests -- --exact --test-threads 1 host::tests::archives::external_changes_update_the_presented_library
```

The native harness launches its ignored child-process entry point with each
test's own fixtures.

To run one scope, append it to the direct command, such as
`pwsh -NoProfile -File scripts/verify-native.ps1 -Scope Independent`.

| Scope         | Verification                                                                                                                                                                                                                   |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `Routine`     | The default. `Workspace` and `Independent`.                                                                                                                                                                                    |
| `Workspace`   | `Static`, `Tests` and `Release`.                                                                                                                                                                                               |
| `Static`      | Formatting, the [routine loading check](#routine-loading-check), dependency graph, compilation of all targets and Clippy with warnings denied (also with `native-tests`).                                                      |
| `Tests`       | Non-interactive workspace tests except `domain` and `epub`.                                                                                                                                                                    |
| `Release`     | Build the locked production executable and report its SHA-256 hash.                                                                                                                                                            |
| `NativeBuild` | Compile the release test harness without running it or opening windows.                                                                                                                                                        |
| `Independent` | Compile and test `domain` and `epub` in separate Cargo invocations.                                                                                                                                                            |
| `Smoke`       | The real-window process lifecycle cases behind `just smoke`.                                                                                                                                                                   |
| `Native`      | The real-window integration suite behind `just test-native`: every `host::tests` case except the smoke cases. It lists the selected tests first and fails if none are selected, any is ignored, or any does not report a pass. |

To exercise the native launch arguments from a development shell, run
`cargo run --locked -p archeion --profile interactive -- --open-epub "C:\Books\A book.epub"`.
The native host also accepts a single EPUB path or a local `file:` URL. Until
the native Reader exists, it checks the file and reports either the file's
problem or that it cannot show EPUB files on their own yet; no window opens.
Run interactive keyboard, IME, accessibility, performance, packaging, and signing
checks separately when they apply.

### Component gallery

`just gallery` (or `cargo run --locked -p archeion --profile interactive --example gallery`) opens one
window that composes every shared `ui` control, asset, state and motion with
mock data, for review before they reach a feature view. Its toolbar switches the
theme (including a simulated High Contrast Black), icon family, density, text
scale and animations for every section at once, and an activity log records
what each control ran. It reads no preferences and touches no archive. Its
source is `crates/archeion/examples/gallery/`; add a section there when a new
shared control lands.

### Routine loading check

`scripts/check-routine-loading.ps1` enforces STATE-051 and STATE-052 over the
production sources of `crates/ui`, `crates/views` and `crates/archeion`. It
skips test modules (`tests.rs`, `tests/`, `#[cfg(test)]` and `#[test]` items).
It first proves its rules against `scripts/fixtures/routine-loading/`, where
each `// reject: <rule>` comment marks a line the check must report and every
other line must pass. Pass `-Path <file>` to check one file.

- `routine-copy` rejects a string literal that starts with routine filler
  (`Loading`, `Opening`, `Fetching`, `Preparing`, `Retrieving`, `Initializing`,
  `Starting up`, `Getting ready` or `Waiting`, optionally after `Still` or a
  format placeholder), contains a waiting phrase such as `Please wait`, or starts
  with a progressive work verb (`Saving`, `Scanning`, `Importing` and the others
  listed in the script) and ends in an ellipsis (`…`, `\u{2026}` or `...`). An
  `-ing` noun such as `Reading settings…` or `Spacing…` stays an action label.
  Literals that only reach an accessible name (`aria_label`, `aria_description`
  or the name passed to `ui::loading`, written with its path), the `eprintln!` log or a diagnostic
  (`expect`, `panic!` or `unreachable!`) are exempt. An operation's stage
  (`Stage::Running`) or measured value (`Progress::Measured`) may use the
  work-verb shape for real long-running work (COPY-016), never the named filler.
- `indicator-glyph`, `indicator-turn`, `indicator-role` and `indicator-busy`
  keep the routine glyph, turning, `Role::ProgressIndicator` and the busy state
  in `crates/ui/src/loading.rs`. Only `crates/ui/src/feedback.rs` also exposes a
  running operation's progress role and busy state. The folder tree's disclosure
  chevron may turn a quarter circle with expansion progress. The check still
  rejects other rotations in the same file.
- `indicator-embed` rejects a call to `ui::loading` from another `ui` module.
  The region that owns the wait wraps itself. No compact action spinner exists
  until its first owner adds one (CMP-005).

The check reads each literal at its call site, so it cannot follow a string
through a variable into an accessible name. Write such a name inline in its
sink. Filler is matched at the start of a literal, so a sentence such as
`Your library is loading…` and filler assembled from fragments are not
detected; destination reviews cover them. A busy phrase whose ellipsis is not at the end
(`Importing… 3 of 10`) is not detected either. Nested block comments end at the
first `*/`, which can hide or add a report. Change a rule or an exempt sink only
with a matching fixture case, and add feature-specific checks with the
destinations that introduce them.

The `ui` tests verify the shared readiness, loading and outcome mechanics on a
controlled clock.

### Prepare and verify offline

While connected, check out the exact revision you intend to build. Install the
toolchain and components from `rust-toolchain.toml` and the MSVC x64 tools,
Windows SDK with `rc.exe` and `fxc.exe`, PowerShell 7, and `just` described above.
Use rustup 1.29.3, which supports disabling automatic toolchain installation.
Keep the verified tool installers or archives with their publisher signatures or
checksums if you need to provision another machine offline. Confirm `pwsh` and
`just` are on `PATH` and, from the repository root, run:

```powershell
rustup show active-toolchain
rustup component list --installed
rustup target list --installed
pwsh --version
just --version
cargo fetch --locked --target x86_64-pc-windows-msvc
```

Verify the installed Rust version, `rustfmt` and `clippy` components, and Windows
x64 MSVC target against `rust-toolchain.toml`. Keep the populated registry index,
crate archives and Git caches together in the same `%USERPROFILE%\.cargo` (or
`CARGO_HOME`) used for verification. `Cargo.lock` identifies the exact registry
packages and Git commits. Repeat the fetch after a lockfile change. A clean
build needs the prepared sources and can start with an empty `CARGO_TARGET_DIR`.

The current native gate needs no separately acquired test fixtures or bundled
assets. The locked GPUI source supplies the Windows resources and HLSL shader
inputs, and the installed SDK compiles them locally. When a native check adds
external fixtures or assets, prepare its documented pinned copies with their
checksums and license notices before disconnecting. Use the corresponding
local generation instructions for generated inputs.

Disconnect or use a Windows desktop environment with network egress blocked.
Run `just verify-offline` or `pwsh -NoProfile -File scripts/verify-native.ps1 -Offline`.
The script uses Cargo `--frozen` for graph and build commands and disables rustup
automatic installation. Run a clean release build by pointing `CARGO_TARGET_DIR`
at a fresh directory. The locked and prepared frozen release commands are:

```powershell
# Connected, with a fresh target directory
just build-release

# Disconnected, with a different fresh target directory
$env:RUSTUP_AUTO_INSTALL = '0'
cargo build --frozen --release -p archeion --target x86_64-pc-windows-msvc
```

If Cargo reports a missing package or Git checkout, reconnect and repeat the
locked fetch for this revision and target using the same `CARGO_HOME`. If Rust,
PowerShell, `just`, or an SDK tool is missing, repeat the relevant installation
step above and then rerun offline. If the lockfile needs an update, reconcile
it with the manifests as an intentional dependency change before preparing a
new offline build. Record the source revision, lockfile and executable SHA-256,
and installed tool and SDK versions for release-build verification. Signing and
publication use the separate release workflow.

### Native storage paths on Windows

The native host resolves per-user paths through the Windows known folders.
The installed identity is
`com.archeion.native`. Development uses `com.archeion.native.dev`.

| Location                                        | Contents                                                                                                          |
| ----------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| Local AppData / installation identity / `data`  | App-wide durable preferences, archive registry, custom themes and installed dictionary resources                  |
| Local AppData / installation identity / `cache` | Rebuildable app-wide indexes and cache                                                                            |
| Local AppData / installation identity / `logs`  | Diagnostics                                                                                                       |
| Local AppData / installation identity / `temp`  | Transient work                                                                                                    |
| Roaming AppData / `com.archeion.desktop`        | Preserved Tauri application data and settings                                                                     |
| Selected archive / `.archeion-native`           | Native archive metadata, including durable records and recovery data, with a separate cache area for derived data |
| Selected archive / `.archeion`                  | Preserved Tauri archive metadata and backups                                                                      |

Select an existing filesystem directory. Native storage initialization
requires the selected directory and its ancestors to be accessible and rejects
reparse points along the selected path or at
the native metadata boundary, and refuses an existing metadata directory with
a missing or unsupported layout marker. The two archive metadata names,
`.archeion-native.initializing`, and the native and Tauri application identity
names are reserved. Book discovery
skips subtrees with these names, including backups and recovery copies.
EPUBs remain in the selected archive.

#### File operation authorization

Use `domain::operation_targets` for archive targets and explicitly selected
EPUB imports and exports. Archive-relative paths use validated Windows names.
The service rejects traversal, device names, alternate streams and app-owned
storage names. It opens relative to a live directory handle and refuses
reparse points even when they lead back into the archive. Windows reports the
resolved names, so short names cannot expose a reserved directory or hide a
destination collision. Explicit import and export selections use local disk
paths. Copy opens the selected source for reading, and Move requests delete
access for that exact file.

Record the selection before showing a confirmation and authorize it again at
execution. Authorization checks the bound archive, directory identities and
the existing target's Windows file ID and metadata. For EPUB operation
selections, it also compares a SHA-256 revision of the bytes read from the open
file, within the local EPUB size limit. Run authorization that reads an EPUB
away from the UI thread. Keep the returned guard alive and use the live handles
for the effect. A new name can be claimed after authorization,
so use handle-relative creation or rename with replacement disabled. EPUB
format validation remains part of the consuming operation. Changes to multiply
linked or read-only files fail. Cache cleanup accepts only a direct file in the
validated native `cache` directory, so records and recovery copies remain
outside its scope.

#### EPUB operation recovery

`domain::operation_targets::EpubOperations` provides a single-file Copy import
and installation of a prebuilt EPUB replacement. Give each new request an
archive-unique attempt ID. A completed ID can be inspected with `receipt`.
Run `recover` before attempting another mutation when the archive reports a
pending operation.

The version-1 layout under `.archeion-native/epub-operations/` uses an exclusive
writer lock and one `active.json`. It names the attempt and binds the archive
and attempt directory identities. Each attempt has its own folder named by
its hexadecimal ID. Its intent binds the attempt and records the relative
Windows path, ancestor identities, and the file IDs and exact SHA-256
revisions of the candidate and optional original. The record is published
after the candidate has been copied, checked, and flushed. Imports may include
diagnostic candidates.
Replacement checks the staged package through the same open handle.

Copy installs with a handle-relative rename that refuses existing names.
Replacement first moves the exact authorized original to `original.epub` in
the attempt folder, then installs the candidate with the same no-replacement
primitive. The destination can be briefly vacant. Cancellation is honored
before the first rename. After installation, the result records the applied
revision even if cancellation was requested. A separate atomic
`receipt.json` binds the historical outcome to that attempt and directory before
the active marker is removed.

Recovery checks the saved parent and file identities against live handles. It
can publish a missing receipt for an installed candidate. If replacement
stopped after moving the original and the exact candidate is still staged,
recovery binds its rollback decision to that attempt and candidate before
restoring the original into a vacant destination. A conflict leaves the
files available for inspection and keeps the attempt pending.

These checks cover process exits on local Windows storage. The protocol
flushes staged bytes and uses same-volume renames. A power or device failure
can leave missing or inconsistent artifacts, in which case recovery requires
inspection. Attempt receipts, restored or interrupted candidate bytes, and
successful replacement originals are retained in the operation directory.
Cache and ordinary backup cleanup exclude this directory. I and J own the
production workflows and record refresh, and S owns maintenance of settled
recovery artifacts after they are no longer needed.

#### Native record schema

The native domain uses versioned UTF-8 JSON files for preferences and reading
records. Preferences are small and read as a group. Reading state is normally
accessed for one book, so each book has its own file and a position change does
not rewrite the archive's reading history. Files travel with the archive and
can be inspected for recovery. This workload needs atomic replacement of one
record at a time. A database would add an engine and journal policy to the
current workload, including path and auxiliary-file handling at the Windows
authorization boundary. Reassess the choice if measured workloads require
indexed or multi-record transactions.

Preferences and archive reading records use a `records/` directory. Its
`schema.json` selects store version 2 independently of the parent directory's
`layout` marker. It identifies the store as `preferences` or `reading` and
declares record baseline 1. Each JSON
record carries its own `version` and `data`. Since record version 2,
`revisions` contains a required unsigned counter for each writable field.
Reading records and preferences write version 4. Preference
version 3 added the native preference fields, and version 4 adds shortcut
overrides and their counters. Version 1 starts counters at zero. Native
preference records at versions 1 and 2 still require their two saved booleans,
and version 2 requires both counters. The reader supplies defaults and zero
counters only for the newly introduced fields. The original bytes stay active
until the next successful commit.

| File under `records/`   | Owner and data                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `preferences.json`      | One per native installation. General, Window, Appearance, Library, Import, Storage, Reader, and shortcut resets have separate scopes. Books, Folders, and Series have independent view, sort, and card size fields.                                                                                                                                                                                                                                                                                                                                                                                   |
| `reading-<sha256>.json` | One per archive and stable book ID. The filename uses the lowercase SHA-256 of the exact UTF-8 ID and the record repeats the ID for verification. `last_opened_at_ms` is optional UTC Unix epoch milliseconds. `position` is an optional EPUB v1 point for the same book. `progress` is an optional measured value from 0 to 10,000 basis points for that source revision. `layout` is `archeion` or `publisher`. Reading record version 4 requires the Boolean fields `is_favorite` and `manually_marked_read` and a `favorite` revision. Missing and null optional fields represent no saved value. |

Book IDs come from the archive's identity owner and are case-sensitive. They
never serve as filesystem paths. The position field embeds Branch B's encoding
directly, including its source SHA-256 and text revision. Consumers resolve
positions against the current publication before use and retain unresolved
positions as durable data. Preferences are bounded at 1 MiB. Each reading
record is bounded by the EPUB codec's 64 MiB payload limit plus 8 KiB for the
record envelope and book identity.

Reading versions 1 and 2 open with Archeion layout, unknown measured progress,
and the committed position revision as the last accepted revision. Versions
1 through 3 default both new flags to false and the favorite revision to
zero. Reading preserves their bytes until a successful edit. To write from
a Reader, the archive identity owner supplies its tracked book ID and path.
The consumer opens through that authorization and admits its usable
initial point before receiving a writing capability. Verify each candidate
point against the publication and its semantic text projection before
admission or acceptance. Last-opened history
advances monotonically by the supplied timestamp. Per-book layout is an
independent edit.

Reserve each accepted position before deferring its publication. The archive
store lock orders reservations across windows and processes. A reservation
advances `accepted_position` while keeping the previous durable position and
progress. Only the current reservation can set both values and advance
`position` to match. A retry uses the original accepted update. A gap after
restart means a newer update remained unsettled, so the previous value remains
available along with the unsettled outcome. Resolve that saved point using
the current EPUB and projection. If source reconciliation is unresolved,
retain the point and keep its previous measurement out of current progress.

Favorites, manual completion and clear-progress edits take the tracked book
ID in its owning archive. The favorite revision is independent of the
position order. A successful completion, undo or clear advances both position
counters together, invalidating older queued positions. Completion and undo
preserve the committed point and measurement. Clear removes the point,
measurement and manual flag together. All three preserve last-opened history,
layout and annotations. A failed publication preserves the active record
and any flushed draft follows the existing record recovery path. Only a
published edit supersedes existing reservations. Status uses manual
completion or a current measured value of at least 9,950 basis points to
show 100%. An unread status has no progress badge.

The native defaults table in the migration functional specification supplies
the schema defaults. The Rust preference model defines the stored snake-case
fields and permitted choices. All current fields are required except optional
`window_placement`, which is absent or null until valid physical-pixel bounds
are saved with placement enabled. Window reset or disabling placement clears
the bounds. General reset applies to startup, updates, destructive confirmations
and Reader route restoration. Library details width is 280–480 logical pixels.
Reader size is a whole value from 14 to 28; line height is stored in whole
tenths from 14 to 20. Font labels are trimmed, nonblank, free of control
characters and at most 256 Unicode scalars. Library filters store independent
normalized selections. Unknown fields, invalid values and unsupported
versions fail validation with the active bytes preserved.

Version 4 requires a `shortcut_overrides` object keyed by the eight configurable
CMD-005 command IDs. An absent command uses its default, `"cleared"` unassigns
it, and a `binding` stores a lowercase key with Ctrl, Shift, Alt, and Windows
modifier flags. Printable keys use Windows US key equivalents. A
shifted symbol such as `@` is stored as `2` with Shift. Capture and dispatch
must map the active keyboard layout to and from those key equivalents. The
domain accepts only valid, nonreserved chords and checks
for conflicts in overlapping contexts. A command's own default is stored by
omitting its override. Shortcuts have a matching revision object with a
required counter per command. Versions 1–3 supply absent overrides and zero
shortcut counters in memory. Opening them preserves the original record until a
successful write.

Use the committed `Preferences::shortcut_overrides` and `ShortcutCommand`
inventory for Settings and contextual action dispatch. Validate a proposed
binding against the current snapshot for feedback. A scoped edit checks the
latest committed record under the same lock as the write. If another command
uses a shortcut's default in an overlapping context, single reset returns a
conflict until that binding is moved or cleared. Reset all removes all
overrides and advances their counters together.

The preference record stores selected theme, fonts, and icon family. Catalog
availability and system appearance resolve effective choices in memory and
never modify the saved selection. Reader typography is independent of
application fonts. Per-book layout belongs to its book's reading record.
Version 3 has no shortcut override fields; command defaults apply.

Open stores through validated Windows directory handles. For each mutation,
the writer acquires an exclusive `records.lock` handle in the owning store,
checks the version and reloads the target record. A competing writer receives
a sharing error and may retry. Independent archive stores and application
installations use independent locks. The writer flushes an exclusively created
`records.pending` file and atomically renames it within the same directory.
Keeping the target open without delete sharing makes replacement fail with the
previous record intact. Successful writes acknowledge the completed replacement.

Use a store snapshot for edits based on previously read values and for work
deferred by a consumer. A snapshot binds the mutation to its installation or
archive and book. Under the lock, the writer compares the targeted field's
revision, merges the edit into the latest record, and advances only that field.
A stale field conflicts even if intervening edits restored its original value.
Other fields and other books do not invalidate the snapshot. A guarded group
reset checks every field it will reset and assigns them one revision greater
than the highest previous field revision in that group. A failed attempt does
not advance a revision. The acknowledgment carries the committed revision.
If a follow-up refresh fails, the caller receives the refresh error with the
acknowledgment and can retry the read. Immediate setters apply an explicit
value against the latest record under the same lock.

If the writer exits before the rename, the previous record stays authoritative.
A failed record rename also keeps the previous record and leaves the flushed
draft available. The next writer checks the active schema and target under the
store lock before moving a leftover `records.pending` file to
`records.interrupted` without replacement.
If interruption occurs after the rename to the active record, reopening reads
the committed replacement. A staged record never supplies a default or a saved
value. The proof covers process interruption on local Windows storage. SMB
behavior and recovery after power or media loss require separate evidence.

Missing records in a valid store have the defaults or absence described above.
Preferences opening validates the single preferences record. Reading records
are validated per book when accessed. A missing or malformed active marker
fails opening, and an inaccessible file returns the OS error. Unsupported
versions are refused before replacement. An existing active directory must
have its expected marker. Clean initialization writes and flushes the marker
inside a reserved `*.initializing` sibling, then renames the directory without
replacement. A restart can complete a recognized stage. Unexpected stage
entries and unrecognized marker bytes are preserved for inspection.

Store version 1 is upgraded under the same lock used for record edits. The
upgrade validates the source and replacement schema, saves the exact old
marker as `schema.v1.recovery.json`, then activates the new marker with a
flushed atomic replacement. Schema writes use `schema.pending`, leaving any
staged record available for recovery. Version 1 record bytes remain in place and use
the same validation. This marker-only conversion requires no reading-history
scan. Reopening a valid current store uses its active marker and records.
Reopening the old version reuses an identical recovery copy if present.
A conflicting recovery copy or a missing active marker requires inspection.

Keep one emergency recovery marker for the version 1 transition in each
upgraded store for as long as that store exists. It contains only the previous
schema marker. The per-record addition of revision counters uses the ordinary
staged write and interrupted-draft retention policy. Inactive, recognized
initialization stages can be resumed while the final path is absent. Retain one
record draft for inspection. If another failed or interrupted write leaves a
second draft, the next write reports a conflict and preserves both files for
explicit recovery. Ordinary reads still use the committed record. Emergency
recovery lives under `records/`, separate from retained EPUB writeback copies
and cache cleanup.

#### Archive registry

`domain::archive_registry::ArchiveRegistry` owns the registered archives and
the active selection for one installation. It uses the same record store
mechanics in its own `registry/` directory beside `records/` under the
installation's `data` directory. The schema marker names the store
`registry`. `archives.json` (record version 2, at most 4 MiB) holds `next_id`,
the `archives` list and the optional `active` ID. Each entry has a numeric `id`,
a `display_name`, the resolved `root`, `registered_at_ms` and optional
`last_opened_at_ms` (UTC Unix epoch milliseconds). `revisions.registry` advances
on every committed change.

IDs are issued from `next_id` and never reused, so a forgotten and re-added
directory receives a new ID. A display name is trimmed, nonblank, free of
control characters and at most 255 Unicode scalars, and never renames the
directory. It defaults to the directory name, or to the displayed path for a
volume root or a name without visible characters. The root is the verbatim
normalized final path that Windows reports for the opened directory handle.
Two entries cannot share a root under Windows ordinal case-insensitive
comparison. Case, short names, verbatim prefixes, `/` separators and trailing
separators therefore resolve to the existing entry. A case-only rename updates
the stored spelling only when the registered spelling now opens that same
directory. In a case-sensitive directory, a sibling that differs only by case
is refused with `AlreadyExists` and the entry keeps its directory. UNC
spellings of a local directory, such as an administrative share, are distinct
locations. Paths through reparse points, parent traversal, relative paths,
device paths and the reserved storage names are refused. Registration
validates the root, its default name and the spelling before claiming
`.archeion-native`, then writes the registry. A refused root writes nothing.
Unknown fields, duplicate IDs or roots, a non-verbatim root, an unregistered
active ID, an out-of-sequence ID or an invalid name fail validation and leave
the active bytes unchanged.

`availability` opens a registered root without writing. It reports `Missing`
when the volume is present and the path is not found, `Inaccessible` for a
removed drive, an offline share or denied access, and `Unsupported` when the
path names a file, a reparse point or a reserved location. The entry is
retained in every case. Each process opens one `ArchiveRegistry` and shares
it, because that instance serializes access. A second instance, or another
process, that meets a held store lock receives a sharing error.

Registry operations return `ArchiveError`, which separates an invalid name
(`NameProblem`), an unusable location (`Location` with its availability), an
existing destination, a location that belongs to another entry (`Conflict`), an
unregistered ID, a reconnection of an available archive, a storage failure and
an incomplete creation. A refused operation does not write the registry. Opening
and reconnecting claim `.archeion-native` before the registry write, so a claim
can remain in the chosen directory if that write is refused or fails.

- `register` opens an existing directory, including an empty or nested one,
  and `activate` selects it only while it is available. An unavailable entry
  stays registered for a retry.
- `create_destination` validates a parent and a new folder name and returns
  the displayed destination without writing. `create` repeats every check,
  creates the folder without replacing anything, claims `.archeion-native` and
  registers the folder name. Leading whitespace is ignored. A folder name may
  not end with a space or period, contain separators, `< > : " | ? *` or
  control characters, exceed 255 UTF-16 units, or use a Windows device name or
  a reserved storage name. The location of a registered archive, even a
  missing one, is refused. If initialization or the registry write fails, the
  new folder and the metadata it began are removed; anything else found inside
  keeps the folder and the error is `Incomplete`.
- `reconnect` points an unavailable entry at a directory the user chose,
  keeping its ID, name, history and selection. A directory registered as
  another archive is refused, and nothing is matched automatically.
- `rename` changes only the trimmed display name. `forget` removes only the
  entry and clears it as active. Neither touches the directory.
- `reveal_target` returns the displayed path of an available archive for the
  host's Explorer launch.
- `validate_folder_name` applies the folder-name rules of `create` without
  touching the filesystem, for validation while the user types.
- `reset` is the recovery for a registry that cannot be opened because its
  record is damaged (`InvalidData`) or was saved by a newer version
  (`Unsupported`). It renames the whole `registry/` directory to
  `registry.unreadable-<ms>` (or `-<ms>-<n>`) beside it, keeping every byte, and
  opens a new empty registry. A readable registry is opened as it is, and any
  other failure, such as a held store, is returned without moving anything.

#### Startup and Archive Manager

The host opens preferences and the archive registry together, off the UI
thread, once per process. A normal launch opens Main with the active archive
when the startup preference is Open last archive and that archive is
available; otherwise it opens Archive Manager. An unavailable last archive is
never presented. Archive Manager lists it with its problem and offers Open,
Locate folder, Rename and Forget. A damaged or newer registry opens Archive
Manager with Try again and Start a new list (`reset`); an inaccessible one
offers Try again only. If preferences cannot be opened, Main reports the
failure as before.

Archive Manager is one window. Its view emits typed requests and the host runs
each registry operation on the background executor. A window accepts one
operation at a time. Open, Open existing folder and Create first prepare the
archive's Library, then activate the archive, open or update Main and close
Archive Manager. Until the activation commits, Main keeps what it presents and
the registry's active archive is unchanged; a Library that cannot be prepared
is reported in Archive Manager and changes neither. An added archive that
cannot be prepared or activated stays in the list to be opened from there.
Closing Archive Manager before the Library has opened in this process resumes
startup with the last archive that was available at launch, or exits when there
was none; locating or rechecking an archive is not a selection. A pending
archive operation keeps the process alive until its commit settles, and an open
that settles after startup resumed switches Main to that archive.

The host's Library owner (`host/library.rs`) runs every reconciliation of an
archive: it opens the `BookCatalog`, reads its generation, scans with a
per-request cancel flag and publishes, scanning again up to three times when the
catalog changed meanwhile. A request for an archive and folder that is already
being reconciled joins that work. Work that neither Main nor a pending request
waits for is cancelled. Work cancelled before it publishes leaves the catalog
unchanged, and a cancelled result is never shown, even if it finished.
Exiting cancels all of it, and the process waits for it to settle. Main presents the archive's name and books together: one loading
indicator while no snapshot exists, then the counts, a confirmed empty archive,
or a failure with Try again. Reconciling the presented archive again keeps its
snapshot until the new one is accepted. Every open of an archive reconciles it:
the native Library has no snapshot store apart from the catalog and the cached
facts, so the Scan on startup preference is not read yet. Covers are not
requested before the reveal.

Measure time to usable data (open to accepted reconciliation) for 50, 500 and
2,000 EPUBs, first open and reopen, in a release build:

```powershell
cargo test --locked --release -p domain --test book_catalog measures_time_to_usable_data -- --ignored --nocapture
```

The Library indexes an accepted snapshot once, off the UI thread, and derives
each Books query from that index (`domain::book_query`): search, filters, sort,
count and the reason for an empty result. Only the latest query publishes, and
the previous result stays shown until it does. Measure index creation and
queries for 50, 500, 2,000 and 10,000 books with the fixture and query of the
Tauri `libraryPerformanceEvidence` test:

```powershell
cargo test --locked --release -p domain --lib measures_library_query_workloads -- --ignored --nocapture
```

In host tests, `ARCHEION_HOST_TEST_ROOT` scripts the Windows picker for
archive operations and the interim file input: `pick-folder` holds the path to
return, `pick-cancel` dismisses it and `pick-fail` fails it.
`hold-archive-<stage>` and `resume-archive-<stage>` hold the `open`, `create`,
`commit`, `change`, `reveal` and `store` stages, and
`hold-library-scan-<folder name>` and `resume-library-scan-<folder name>` hold
the Library work for one archive folder. `hold-library-watch-<folder name>`
and `resume-library-watch-<folder name>` hold that folder's watch at its first
notification, so later changes overflow.

#### Archive scanning

`domain::archive_scan::scan` lists an `ArchiveTargets` root and returns its
folders, its EPUB files with their size, last write time and `epub` metadata
inspection, and the entries it did not examine. It never changes the
archive's folders or EPUBs; it refreshes the derived cache described below.
Each folder and file is opened relative to its open parent and Windows refuses
reparse traversal, so a scan cannot leave the archive or loop. Names ending in `.epub`
in any case are books. The reserved storage names are skipped at every level,
which excludes native and legacy app data, backups and operation stages.
Folders at the root that are both hidden and system, such as a volume's
`$RECYCLE.BIN`, are skipped. Interrupted legacy imports (`*.epub.tmp-import-*`) are not EPUB
names.

The result never reports an unexamined entry as empty. Links and junctions are
reported and not followed. A folder that cannot be listed, a name Archeion
cannot address (such as `CON.epub` or a trailing dot), a non-link reparse point
such as a cloud placeholder, and a folder deeper than `MAX_FOLDER_DEPTH` (64)
are reported as issues. `ArchiveScan::examined(path)` is false at and below
them, so a known book there is not confirmed missing. A root that is missing,
cannot be listed or is no longer the selected directory fails with
`Unavailable`. Setting the cancel flag returns `Cancelled` without a result.
At most `MAX_INSPECTIONS` (4) EPUBs are open and inspected at once, behind a
queue of 64. Discovery holds one directory handle per level plus those of
queued EPUBs.

Measure complete scans of 50, 500 and 2,000 EPUBs without and with cached
source facts, and cancellation, in a release build:

```powershell
cargo test --locked --release -p domain --test archive_scan measures_scan_workloads -- --ignored --nocapture
```

On a volume that keeps file IDs stable across renames, which includes NTFS and
ReFS but not FAT, each scanned EPUB also carries its volume serial number and
128-bit file ID.

#### Book identity

`domain::book_catalog::BookCatalog` owns each archive's book IDs. Reading
records and other archive data are keyed by them. The catalog is the versioned
record `books/books.json` under the native metadata directory, in the store
format described above, with store name `books`. It is bounded at 64 MiB. Each
entry holds a random ID of the form `book-` followed by 32 lowercase hex
digits, the path relative to the archive root with `\` separators, a
`detached` flag, an optional pending move destination, the file ID, size and
last write time, the package identifier, title and author, and the time the
book was first listed. A path is a JSON string, or an array of UTF-16 code
units when a name is not valid Unicode. The `generation` revision advances
with every change to the catalog.

Read `generation()` before scanning, then pass it with the scan to `publish`.
If the catalog changed in between, or the scan or generation belongs to another
archive, `publish` returns `Stale` and writes nothing. Each scanned EPUB keeps
a known ID on the first of these that applies:

1. It is where a pending application move expected it, with the same file ID,
   or the same size and write time where IDs are unavailable.
2. It has the record's file ID, and no other scanned EPUB or record has that ID.
3. It is at the record's path. Windows rules for case apply, and names that
   differ only by case are told apart by their exact spelling.
4. The record's old place was examined, and either the package identifier is
   unique among both the scanned EPUBs and the records and the titles do not
   differ, or the size and write time are unique on both sides and the file
   name or the title and author match.

A file whose identifier contradicts the record never keeps its ID. Without an
identifier on both sides, a different title contradicts. Titles compare after
trimming and lowercasing only, so a rewrite into another Unicode normal form
also differs. A file that could not be read keeps its association and the
record's evidence. Every other EPUB becomes a new book.

A known book not found is `Missing` when its place was examined. It is
`Unavailable` when its place was not examined, or when two names there differ
only by case and neither is spelled as recorded. It is `Replaced` when another
publication holds its path. A replaced record is detached, so it no longer
claims the path, and it can return only through step 4. A missing or replaced
record also drops its file ID, which the volume may reuse. Records are never
removed by a scan.

Call `expect_move(from, to)` before an application rename or move of a book or
folder. An accepted reconciliation finds each affected book at either path,
and the move stays pending until the book is found at its destination. The
move owner settles a failed move; G.5 provides no cancel operation yet.

Measure reconciliation of 50, 500 and 2,000 EPUBs in a release build:

```powershell
cargo test --locked --release -p domain --test book_catalog measures_reconciliation -- --ignored --nocapture
```

#### Derived cache

The `cache` directory under the native metadata directory holds data that can
be rebuilt from the archive's EPUBs. Its files are replaced atomically but not
flushed. A file that is unreadable, damaged, from another format version, or
torn by a system failure fails validation and is rebuilt. Cache problems are
warnings: they never fail a scan or report a completed file operation as
failed. Cache cleanup removes only files in this directory, so book IDs,
reading records and recovery data are unaffected.

`sources.json` stores the facts from the last complete scan, bounded at 64 MiB.
Each entry holds the EPUB's path, size, last write time and change time, its
file key, and either its `epub` metadata or the diagnosis of an invalid
package, which inspection shortens to 512 bytes. A scan reuses an entry only
for an EPUB at the same path with the same size and both times, and does not
open that EPUB. Windows moves the change time on every write, rename and
attribute change, including a copy that keeps the original write time, so a
cached file key cannot describe another file. EPUBs that could not be read are
not cached, and a cache that lists a path twice is rebuilt. Saving stops at the
size limit instead of building the whole file first.
`ArchiveScan::cache_warnings` reports a discarded or unsaved cache, and
`ScanWork` counts inspected and reused EPUBs. A cancelled scan does not write
the cache. The `version` field identifies the format and `inspection` the
`epub::INSPECTION_VERSION` of the facts; a cache with another value of either
is rebuilt. Change `INSPECTION_VERSION` whenever metadata extraction or cover
selection changes.

`BookCatalog::cover(book, path)` returns a PNG thumbnail that fits within
320 × 480 pixels, or reports that the EPUB declares no cover or that its cover
cannot be used. The cover is the EPUB 3 `cover-image` item, or else the item
named by an EPUB 2 `cover` meta element. It must be a JPEG, PNG, GIF or WebP
image of at most 20 MiB, 12,000 pixels on a side and 16 Mi (16,777,216)
pixels, with a 128 MiB decode allocation. The pixel limit leaves room for a
decoder's working copy, such as lossless WebP's, beside the 4-byte-per-pixel
output. A smaller image keeps its size. Each book has one cached file,
`<book ID>.cover`. It starts with a line naming the thumbnail format version,
the `epub::INSPECTION_VERSION` and the EPUB's size, last write time and change
time, followed by the PNG or a marker for no cover or an unusable cover. A
cached cover is used only for the same revision and only after it decodes as a
thumbnail. A rename or move changes the revision, so the cover is generated
once more. While a cover is generated the EPUB is open for reading, which
keeps writers out, so the cached revision describes the bytes read. An EPUB
that cannot be read returns an error and caches nothing; a cover that cannot be
cached is returned with `cache_warning`. Covers are requested separately from
scans, so a slow or failed cover never delays a book list. Run the call away
from the UI thread. J regenerates covers after writeback, and S clears the
cache.

Measure cover generation and cache hits in a release build:

```powershell
cargo test --locked --release -p domain --test book_covers measures_cover_workloads -- --ignored --nocapture
```

#### Live refresh

While the Live watcher preference is on, the host watches the archive that
Main presents with `domain::archive_watch::ArchiveWatch`. A watch starts inside
a reconciliation, before discovery, so a change that the scan misses is still
reported. It reads `ReadDirectoryChangesW` notifications for names, sizes and
writes below the archive root on one thread, using an overlapped read with a
64 KiB buffer. The watch reports only that books or folders may have changed.
Changes to the reserved storage names, to top-level hidden system folders and
to existing files that are not EPUBs are ignored, as discovery ignores them.
A notification that the kernel could not keep (an overflow) and a malformed
batch count as changes.

The Library owner collects changes for 250 ms and then reconciles the whole
archive, or repeats running work once it finishes. Book identity therefore
always sees every file, and the cached source facts keep the cost close to
that of a targeted scan. A watch that stops, for example because the folder was
removed, is reported beside the Library with **Rescan archive**, and is not
restarted until the user rescans. A refresh that fails keeps the snapshot and
reports the same way. The watch shares the root with delete access, so it never
prevents renaming or removing the folder. It ends when Main closes, when the
presented archive changes, when the preference is off, and on exit.

Measure the time from a watched change to its reconciliation for 50, 500 and
2,000 EPUBs in a release build:

```powershell
cargo test --locked --release -p domain --test book_catalog measures_watched_change_to_reconciliation -- --ignored --nocapture
```

## Tauri reference and website requirements

Archeion development currently targets Windows and requires:

- Node.js 22.13 or newer. `.node-version` selects the major version for
  development and CI. `package.json` records the minimum supported version.
- pnpm 10.33.0, pinned by `packageManager` in `package.json`.
- Rust and Cargo. `src-tauri/rust-toolchain.toml` pins the legacy build
  toolchain to Rust 1.97.1. `src-tauri/Cargo.toml` declares Rust 1.90 as the
  minimum supported Rust version (MSRV). The testing guide has the local MSRV check.
- PowerShell 7.
- The Windows prerequisites required by Tauri 2.

Install the legacy toolchain before running the Tauri commands from the repository root:

```powershell
rustup toolchain install 1.97.1 --profile minimal --component rustfmt --component clippy
```

## Set up the repository

```powershell
git clone https://github.com/TommyMoonn/archeion.git
cd archeion
corepack enable
corepack pnpm --version
pnpm install --frozen-lockfile
```

Use `pnpm install --frozen-lockfile` for a clean checkout. It installs the versions recorded in
`pnpm-lock.yaml`.

The repository is a pnpm workspace. A root install includes the desktop app
(`archeion`) and the private website package (`@archeion/website`) under
`website/`, using the same lockfile and package-manager version. Keep website
dependencies in that package; the root application keeps its existing Vite
and Tauri toolchain.

For a package-specific clean install, use:

```powershell
# Tauri reference, local coverage, installers, and release builds
pnpm install --filter archeion... --frozen-lockfile

# Website build and deployment jobs
pnpm install --filter @archeion/website... --frozen-lockfile
```

Jobs that need both packages must select both or use the full workspace
install. Do not create a lockfile or duplicate package-manager configuration
inside `website/`.

The website workspace contains the public React landing and MDX documentation.
Its package scripts are available through `pnpm --filter @archeion/website`
or from inside `website/`. See [website development](../website/README.md#local-development)
for commands and browser checks. Pages publishes `website/build/`. Root `pnpm run docs:sync` writes canonical
release history to `website/src/generated/release-history.json`; `pnpm run
docs:check` checks freshness and Node-only source contracts. Neither requires
website dependencies. Run website typecheck/build separately for MDX and links.
After building, `node scripts/check-website-build.mjs` checks the Pages output.
The main-only deployment workflow is independent from releases; see
[publication ownership](DOCUMENTATION.md#public-resources-and-publication).
For releases, finalize prose, sync, docs:check, release:check, then verify; see
the release operator guide.

## Run Archeion

Start the Tauri desktop application:

```powershell
pnpm run tauri:dev
```

Run only the Vite frontend when you do not need desktop APIs:

```powershell
pnpm run dev
```

## Test a cold-start EPUB request

`tauri dev` does not install Windows file associations. Pass the simulated file-open
request as application arguments instead. Use an existing `.epub` file:

```powershell
pnpm exec tauri dev -- -- --open-epub "C:\Books\Example 日本語.epub"
```

The first `--` separates runner arguments from application arguments. A
packaged executable also accepts an EPUB path as its only positional argument,
which is how Explorer's **Open with** command starts it. A valid request opens
only a standalone Reader. Invalid requests fall back to ordinary startup.

## Test standalone EPUB requests on Windows

Install each format independently in a clean Windows environment. Verify
Archeion appears in **Open with** for `.epub` without changing the existing
default viewer. Open a local EPUB with spaces and Unicode in its filename.
Close the only Reader and confirm the application exits.

With the Library open, open a tracked EPUB from the active archive and an
untracked EPUB from another folder. The tracked book should restore saved
progress and annotations; the untracked file should not save book state.
Opening the same file again focuses its Reader. Rapidly open different files,
close one window, reopen its file, and verify the other windows stay open.
A cold-start Reader can also accept another EPUB without opening the Library.

The installed executable accepts the same arguments as the development app:

```powershell
& "$env:LOCALAPPDATA\Archeion\Archeion.exe" --open-epub "C:\Books\Example 日本語.epub"
```

Use the actual installation path for MSI. Verify unsupported network paths,
removed files, malformed EPUBs and files over 256 MiB do not open unsafe
sessions. See [TESTING.md](TESTING.md) for the installed-package smoke commands.

## Build installers locally

Build both supported Windows installer formats:

```powershell
pnpm run tauri:build:windows
```

Stage the validated installers and generate `SHA256SUMS.txt`:

```powershell
pnpm run release:stage:local
```

For an NSIS-only test build, use `pnpm run tauri:build:nsis` followed by
`pnpm run release:stage:local --bundle nsis`. The staged EXE and checksum
will be written to `artifacts/windows` without requiring an MSI or signatures.

These commands build and stage local installers. They do not create a tag or
publish a GitHub Release. Follow the [release operator guide](RELEASING.md) for
release preparation and publication.

The staging step keeps Tauri's versioned build outputs for validation, then
copies the public release assets to stable names:

```text
Archeion-Setup-x64.exe
Archeion-x64.msi
SHA256SUMS.txt
```

Generated build output and staged artifacts are ignored by Git.

The manual Windows installer workflow and automatic release-candidate build
verify staged checksums. They then use `scripts/smoke-windows-installer.ps1` to
install and uninstall the per-user NSIS bundle silently before upload.

The smoke requires a clean Windows runner. It refuses an existing Archeion
installation or default data directory. It verifies the installed executable
and product metadata, the uninstaller and registration, then checks that
uninstall removes the installed state. The MSI is staged and checksum-verified,
but this bounded install and uninstall smoke does not exercise it.

## Migration CI

Every pull request and push to `main` runs four required jobs. Each Windows
job caches Rust dependencies separately. `rust checks` runs `Static` then
`Tests`. `domain and epub tests` runs `Independent`. `windows build and integration`
runs `Release`, `Smoke` and `Native` on one runner so Cargo can reuse compatible
optimized dependencies. Only the test host requests extra line tables.
The Ubuntu website job runs documentation source checks, tooling tests and typechecking,
the production build and artifact validation, and the production website
browser contracts. Checkout logs identify the candidate revision. The native
script logs its toolchain and Cargo commands.

`ci gate` requires every expected job to succeed and both Windows suites to report
passing results. The website test and browser steps require a positive
passing count. Playwright also fails the job when a test passes only after
retry. The gate rejects missing, failed, cancelled, and skipped jobs.
Dependency Review remains an independent PR check. Release follows successful
main-push CI for the exact validated commit.

PRs restore Rust dependencies without uploading a private copy for each PR.
The `native dependency cache` workflow seeds caches on `feat/gpui-port` when
native dependency inputs, the verification script or either workflow changes.
Keep its Windows job IDs and compiler settings aligned with `ci` because both
contribute to the cache keys. A refresh skips compilation on an exact hit.
PR validation always runs, even on a hit. A miss costs a cold build.
Pushes to `main` populate their own caches during ordinary CI.

Use the local Tauri reference commands in [Testing and validation](TESTING.md)
for desktop compatibility comparisons and coverage diagnostics through Branch W.

## Use repository utilities

The pnpm aliases for change packaging, cleanup, and repository exports are
documented in [Project scripts](../scripts/README.md). Use that guide for
command flags and safety behavior.

## Related guides

- [Architecture](ARCHITECTURE.md) describes application ownership and dependency
  boundaries.
- [Design](DESIGN.md) defines the desktop application's visual rules.
- [Testing and validation](TESTING.md) lists the existing local and CI validation
  lanes.
- [Public documentation](DOCUMENTATION.md) explains how to edit and publish the
  React landing and MDX documentation site.
- The [release operator guide](RELEASING.md) covers release preparation and
  publication.
- The [performance measurement guide](performance/measuring.md) documents
  diagnostic procedures.
- The [performance architecture baseline](performance/architecture-baseline.md)
  records retained structural evidence and measurement limits.
