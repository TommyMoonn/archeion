# Bundled fonts

The native application bundles the default application fonts and the Reader's bundled typefaces ([AST-007–AST-010](../../../../.plans/archeion-gpui-migration-specs/gpui-migration/design/assets.md), [TYP-001](../../../../.plans/archeion-gpui-migration-specs/gpui-migration/design/typography.md)). The files are unmodified upstream TrueType fonts. `ui` embeds them at build time and registers them with the native text system before any window opens, so fonts never load from disk or the network at runtime. They are not installed into Windows and do not appear in the installed-font catalog.

Each family directory holds the upstream license with the font files. Only the license line endings are normalized to LF by the repository.

## Sources

[`fonts.json`](fonts.json) is the record of provenance. For each family it names its role, pins the upstream repository, release and full commit, names the download the files came from, and records the SHA-256 of every font file. The asset tests check the hashes, the family name inside each file and the presence of each license.

| Family | Role | Release | Files | License |
| --- | --- | --- | --- | --- |
| [Inter Variable](https://github.com/rsms/inter) | Interface default | v4.1 | `InterVariable.ttf` from `Inter-4.1.zip` | SIL OFL 1.1 |
| [Source Serif 4 Variable](https://github.com/adobe-fonts/source-serif) | Display default | 4.005R | `VAR/SourceSerif4Variable-Roman.ttf` from `source-serif-4.005_Desktop.zip` | SIL OFL 1.1, Reserved Font Name "Source" |
| [Literata](https://github.com/googlefonts/literata) | Reader choice | 3.103 | `fonts/variable/Literata[opsz,wght].ttf` and `Literata-Italic[opsz,wght].ttf` from `3.103.zip` | SIL OFL 1.1 |
| [Atkinson Hyperlegible](https://github.com/googlefonts/atkinson-hyperlegible) | Reader choice | 1.006 | `fonts/ttf/AtkinsonHyperlegible-{Regular,Italic,Bold,BoldItalic}.ttf` | SIL OFL 1.1 |

Inter and Source Serif 4 ship their variable fonts under a separate `Variable` family name. The Windows text system names a variable family after its typographic family name and the default value of any optical-size axis the font does not mark as elidable. The application therefore uses the registered names `Inter Variable Text`, `Source Serif 4 Variable`, `Literata 12pt` and `Atkinson Hyperlegible`, recorded as `registered` in `fonts.json`. Installed variable fonts are named the same way; Segoe UI Variable, for example, is `Segoe UI Variable Text`. The native font test checks that each registered name loads the bundled face.

The application fonts are upright only: no application role uses italics. The Reader typefaces include italics because publications use them.

## Coverage

Inter, Source Serif 4 and Literata cover Vietnamese. Atkinson Hyperlegible 1.006 covers Latin and Latin Extended only, as in the Tauri app. Characters a face lacks, such as Vietnamese in Atkinson Hyperlegible or CJK in any bundled face, are drawn by the Windows font fallback, so the text is preserved.

## Installed fonts

The remaining font roles use installed Windows fonts and are never redistributed. Each resolves to the first installed family in its order, then to a bundled face:

| Role | Order | Last resort |
| --- | --- | --- |
| Monospace | Cascadia Mono, Segoe UI Mono, Consolas, Liberation Mono, Courier New | Inter Variable |
| Reader Book serif (default) | Iowan Old Style, Palatino Linotype, Palatino, Georgia | Literata |
| Reader Clean sans | Segoe UI, Arial | Atkinson Hyperlegible |
| Reader System | The Windows interface font | — |

Availability is fixed for the session: a family installed while Archeion runs is used after a restart. A saved installed family that is not installed keeps its saved value and shows the role default, Inter Variable for Interface, Source Serif 4 Variable for Display and Book serif for the Reader, and the shown font reports the saved family as unavailable.

## Updating

1. Download the pinned release or commit and review its license.
2. Replace the files, keeping the upstream file names, and update `fonts.json` with the new release, commit and hashes.
3. Update the matching entry in `THIRD_PARTY_NOTICES.md` and run `cargo test -p ui --locked`.
