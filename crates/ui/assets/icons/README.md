# Bundled icon families

The native application draws every interface icon through a semantic role, such as `delete` or `back`, resolved in the selected icon family ([AST-001–AST-006](../../../../.plans/archeion-gpui-migration-specs/gpui-migration/design/assets.md)). Lucide is the default. The application mark, window icon, routine loading indicator and publication content are not part of a family.

Each family directory holds its upstream `LICENSE` and one SVG per role, named after the role. The files are unmodified upstream SVGs. `ui` embeds them at build time, so icons never load from disk or the network at runtime.

## Sources

[`icons.json`](icons.json) is the record of provenance and mapping. For each family it pins the upstream repository, release, full commit and asset directory; for each role it names the upstream glyph in every family.

| Family | Style | Release | License |
| --- | --- | --- | --- |
| [Lucide](https://github.com/lucide-icons/lucide) | Standard outline | 1.73.0, the release the Tauri app uses | ISC; Feather-derived icons MIT |
| [Tabler Icons](https://github.com/tabler/tabler-icons) | Outline | v3.52.0 | MIT |
| [Phosphor](https://github.com/phosphor-icons/core) | Regular | v2.0.8 | MIT |
| [Iconoir](https://github.com/iconoir-icons/iconoir) | Regular outline | v7.12.2 | MIT |

The Lucide glyphs are the ones the Tauri app shows. Several have new canonical names in Lucide 1.x, for example `trash` for `trash-2` and `funnel` for `filter`.

## Reviewed fallbacks

A `null` mapping means the family has no glyph with that meaning, and the role uses the Lucide glyph. Each gap was reviewed against the family's catalog at the pinned release. A family with more than six gaps is rejected rather than mixing styles; the asset tests enforce the limit.

| Family | Roles using Lucide |
| --- | --- |
| Phosphor | `file-valid`, `no-image` |
| Iconoir | `file-valid`, `folder-open`, `keyboard`, `series`, `hide-toolbar`, `show-toolbar` |

Where a family has a close glyph with the same meaning, it is used instead of a gap. Some of these share a glyph with another role, because the family has no separate glyph. Each shared glyph was reviewed:

| Family | Roles sharing one glyph | Glyph |
| --- | --- | --- |
| Phosphor | `forward`, `move-to` | `arrow-right` |
| Iconoir | `forward`, `move-to` | `arrow-right` |
| Iconoir | `choose`, `expand` | `nav-arrow-down` |
| Iconoir | `folder`, `folders` | `folder` |
| Iconoir | `file-warning`, `warning` | `warning-triangle` |

Other close substitutes include Phosphor `highlighter-circle` for `highlight` and `file-x` for `file-warning` (a file with a problem), and Iconoir `design-pencil` for `highlight`. A shared glyph needs its label or context to tell the actions apart, as every icon does.

## Reicon

Reicon is not bundled. Its repository is MIT licensed, but it credits Solar Icons (CC BY 4.0) and Zappicon as sources. [Zappicon's license](https://zappicon.com/license) forbids redistributing its icons, in original or modified form. Reicon does not record which source each glyph comes from. Only 776 of its 2,676 outline glyphs at v2.0.0 exactly match a Solar glyph, and many basic glyphs, such as check, close, chevrons and delete, match none. Its `newicons` category has no recorded source.

On 2026-12-07 the maintainer approved shipping the four families above and deferring Reicon (DEP-016). A saved Reicon choice keeps its value and shows Lucide. Reconsider Reicon if it publishes per-glyph provenance or the Zappicon material is relicensed.

## Updating

1. Edit `icons.json`. Pin a full commit and review the upstream license at that commit.
2. Run `node scripts/sync-native-icons.mjs`. It replaces each family directory with the license and mapped glyphs from the pinned commit.
3. Review the glyphs at interface size in every family, including each gap that remains.
4. Run `cargo test -p ui --locked` and update `THIRD_PARTY_NOTICES.md`.

The asset tests check the family and role inventory, the pinned sources, every mapped glyph and reviewed gap, and that every glyph parses and draws. They never check glyph geometry.
