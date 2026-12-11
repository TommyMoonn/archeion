# Caption glyphs

The title bar's Minimize, Maximize, Restore and Close glyphs, as the Tauri app draws them in `src/components/WindowTitlebar.tsx`:

- `minimize.svg` and `close.svg` are the `minus` and `x` glyphs from [Lucide](https://github.com/lucide-icons/lucide) 1.73.0, drawn with a 1.7 stroke as that component draws them. They are licensed under ISC; see [`../icons/lucide/LICENSE`](../icons/lucide/LICENSE).
- `maximize.svg` and `restore.svg` are the component's own outlines.

Caption glyphs are platform caption controls, not icon-family glyphs: they keep these shapes whatever family the user selects (CLR-011, CMP-004). `ui` embeds them at build time.
