[windows]
set shell := ["pwsh", "-NoProfile", "-Command", "$ErrorActionPreference = 'Stop';"]

[private]
default:
    @& '{{ replace(just_executable(), "'", "''") }}' --list; exit $LASTEXITCODE

# Launch the native app with optimized interactive rendering.
run:
    cargo run --locked -p archeion --profile interactive; exit $LASTEXITCODE

# Launch the development build
dev:
    watchexec --restart --debounce 500ms --exts rs,toml,lock --ignore target -- cargo run --locked -p archeion --profile interactive

# Open the shared component gallery with mock data.
gallery:
    cargo run --locked -p archeion --profile interactive --example gallery; exit $LASTEXITCODE

# Build the native workspace.
build:
    cargo build --locked --workspace; exit $LASTEXITCODE

# Build the optimized Windows x64 executable.
build-release:
    cargo build --locked --release -p archeion --target x86_64-pc-windows-msvc; exit $LASTEXITCODE

# Format the native workspace.
fmt:
    cargo fmt --all; exit $LASTEXITCODE

# Check formatting without changing files.
fmt-check:
    cargo fmt --all --check; exit $LASTEXITCODE

# Check compilation of all native targets, including the interactive host suite.
check:
    cargo check --locked --workspace --all-targets; exit $LASTEXITCODE
    cargo check --locked -p archeion --all-targets --features native-tests; exit $LASTEXITCODE

# Lint all native targets, including the interactive host suite, and fail on warnings.
lint:
    cargo clippy --locked --workspace --all-targets -- -D warnings; exit $LASTEXITCODE
    cargo clippy --locked -p archeion --all-targets --features native-tests -- -D warnings; exit $LASTEXITCODE

# Run the native workspace tests. Opens no windows.
test:
    cargo test --locked --workspace; exit $LASTEXITCODE

# Run the routine native gate used by CI. Opens no windows.
verify:
    pwsh -NoProfile -File scripts/verify-native.ps1; exit $LASTEXITCODE

# Run the same routine gate with prepared inputs and Cargo offline.
verify-offline:
    pwsh -NoProfile -File scripts/verify-native.ps1 -Offline; exit $LASTEXITCODE

# Real-window process, activation and shutdown smoke. Needs an isolated interactive Windows session.
smoke:
    pwsh -NoProfile -File scripts/verify-native.ps1 -Scope Smoke; exit $LASTEXITCODE

# Real-window integration suite over the production host. Needs an isolated interactive Windows session.
test-native:
    pwsh -NoProfile -File scripts/verify-native.ps1 -Scope Native; exit $LASTEXITCODE

# Export the filtered local workspace, including plans and reference assets.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
zip *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/zip-project.ps1 --mode workspace @args

# Export committed Git source.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
zip-repo *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/zip-project.ps1 --mode repo @args

# Apply a changed-files ZIP; optional --zip and --dry-run.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
apply *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/apply-changes.ps1 @args

# Review the working tree; use --files for individual paths.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
review *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/review-changes.ps1 @args

# Package a named change set; optional --tracked-only.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
package name="changes" *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/package-changes.ps1 --name @args

# Restore an import backup; optional --backup and --dry-run.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
restore *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/restore-changes.ps1 @args

# Clean generated outputs; use --rust for build caches or --dry-run to preview.
[group("workspace")]
[positional-arguments]
[script("pwsh", "-NoProfile", "-File")]
[extension(".ps1")]
clean *flags:
    $ErrorActionPreference = 'Stop'
    & ./scripts/clean-generated.ps1 @args
