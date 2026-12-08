# Routine loading indicator

`loader-circle.svg` is the unmodified `loader-circle` glyph from [Lucide](https://github.com/lucide-icons/lucide) 1.73.0, the release the Tauri app's spinner uses (`src/components/ui/spinner.tsx`). It is licensed under ISC; see [`../icons/lucide/LICENSE`](../icons/lucide/LICENSE).

The routine loading indicator is not part of an icon family: it keeps this glyph whatever family the user selects ([AST-005, STATE-013](../../../../.plans/archeion-gpui-migration-specs/gpui-migration/design/assets.md)). `ui` embeds it at build time.
