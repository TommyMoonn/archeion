# Native Reader location probe

Run from the repository root on Windows x64 with a desktop session and the
workspace's locked Windows dependencies available offline.

```powershell
pwsh -NoProfile -File crates/renderer/tests/location-probe/run.ps1
```

The runner verifies the supplied Reader files against the migration manifest
and prepares a disposable workspace in `.agent-work/gpui-epub-foundation/`.
It builds the preserved renderer with a probe-only intake adapter that opens
the generated local EPUBs through the current `epub::Publication` API. The
isolated lockfile and the executed probe are recorded by SHA-256.

The hidden native window uses GPUI's Windows text system. The probe draws the
retained renderer's list and text elements, then uses their painted caret
geometry and hit testing. The expected scalar addresses and selected text are
fixed by the authored EPUB fixture. It checks width and font reflow, fresh
opening, a metadata-only revision, replacement, ambiguity, invalid input,
and unavailable input.

This experiment exercises same-document prose ranges. Production encoding
belongs to `epub`. Production projection, resolution, and session recovery
have their own migration checkpoints.
