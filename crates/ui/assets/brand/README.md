# Archeion brand assets

These files are the approved Archeion artwork for the native application (DSN-007, AST-005). They are byte-for-byte copies of production files in the Tauri reference. Do not edit, redraw, recompress or resize them here. `src/brand/tests.rs` pins each SHA-256 value.

| File | Source | SHA-256 | Use |
| --- | --- | --- | --- |
| `archeion-logo-dark.png` | `src/assets/brand/archeion-logo-dark.png` | `89832875ec9f7ce1fe0ef821fef0f6c8e484450ee8c6b058879170ae94e6902d` | Logo on a dark base, 500 × 500 |
| `archeion-logo-light.png` | `src/assets/brand/archeion-logo-light.png` | `49fe7ec9e4128dd1b06b0ade96faafc4ab77f7051c0091869ae2e14f26e1e7ac` | Logo on a light base, 500 × 500 |
| `archeion.ico` | `src-tauri/icons/icon.ico` | `c6440cec34f799a958b8a5bb2c3eee03232760f83a22bf84e95d7aa8e5125f9e` | Executable and window icon: 16, 24, 32, 48, 64 and 256 px |

The owner selected and approved the logo artwork on 2026-11-14. `src/assets/brand/README.md` records that approval, and `scripts/generate-brand-assets.mjs` pins the same logo hashes. `archeion.ico` was generated from `archeion-logo-dark.png` with `pnpm exec tauri icon src/assets/brand/archeion-logo-dark.png --output src-tauri/icons` (`docs/DESIGN.md`) in commit `9e510747`, so it keeps the approved composition.

The artwork belongs to the Archeion project. It is not a third-party asset and needs no separate notice. App icons and logos are not icon-family assets. Changing the icon family never replaces them.

`ui::logo` shows the variant for the shown palette's base: the light logo on a light base, otherwise the dark logo. The `archeion` build script embeds `archeion.ico` as icon resource 1, which GPUI uses for every window. The installer's own icon and registration belong to packaging.
