[windows]
set shell := ["pwsh", "-NoProfile", "-Command", "$ErrorActionPreference = 'Stop';"]

[private]
default:
    @& '{{ replace(just_executable(), "'", "''") }}' --list; exit $LASTEXITCODE

# Launch the native app in development mode.
run:
    cargo run --locked -p archeion; exit $LASTEXITCODE

# Open the shared component gallery with mock data.
gallery:
    cargo run --locked -p archeion --example gallery; exit $LASTEXITCODE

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

# Real-window integration suite that takes focus and injects input. Needs an isolated interactive Windows session.
test-native:
    pwsh -NoProfile -File scripts/verify-native.ps1 -Scope Native; exit $LASTEXITCODE

# Real Windows IME composition. Needs an isolated interactive session with the Microsoft Japanese IME.
test-ime:
    pwsh -NoProfile -File scripts/verify-native.ps1 -Scope Ime; exit $LASTEXITCODE
