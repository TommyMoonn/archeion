# Native Reader location probe

Run from the repository root on Windows x64 with a desktop session and the
workspace's locked Windows dependencies available offline.

```powershell
pwsh -NoProfile -File crates/renderer/tests/location-probe/run.ps1
```

The runner verifies the supplied Reader files against the migration manifest
and prepares a disposable workspace in `.agent-work/gpui-epub-foundation/`.
It builds the preserved renderer with a probe-only intake adapter that opens
the generated local EPUBs through `epub::Publication`. Capture and reopen use
the production neutral encoding and resolution in `epub::location`. The
isolated lockfile and the executed probe are recorded by SHA-256.

The hidden native window uses GPUI's Windows text system. The probe draws the
retained renderer's list and text elements, then uses their painted caret
geometry and hit testing. The expected scalar addresses and selected text are
fixed by the authored EPUB fixture. It checks width and font reflow, fresh
opening, a metadata-only revision, replacement, ambiguity, invalid input,
and unavailable input.

This probe exercises same-document prose ranges. Cross-document and non-text
geometry, session reconciliation, and recovery have later migration checkpoints.

The probe builds the preserved renderer against the workspace lockfile. That
source and this probe's window setup target the GPUI revision the Reader
spike pinned. Since the workspace moved to GPUI 0.3.0, the runner builds
again only after K adapts the retained renderer source and the probe to it.
