# Native Archeion themes

These packages are for the native Archeion app. The current release imports the
version 1 packages in the parent [`themes/`](../README.md) folder instead and
rejects these files.

Archeion Dark and Archeion Light are built into the native app. The six packages
below are optional repository downloads: the app does not bundle, install,
download or list them until you import one.

| Theme                  | Base  | Appearance                                   | Manifest                                        |
| ---------------------- | ----- | -------------------------------------------- | ----------------------------------------------- |
| Archeion Nocturne      | Dark  | Deep graphite with icy-blue accents          | [theme.json](archeion-nocturne/theme.json)      |
| Archeion Mono          | Dark  | Dark neutrals with grayscale accents         | [theme.json](archeion-mono/theme.json)          |
| Archeion Chalk         | Light | Near-white neutrals with grayscale accents   | [theme.json](archeion-chalk/theme.json)         |
| Archeion Classic Dark  | Dark  | The previous built-in dark palette           | [theme.json](archeion-classic-dark/theme.json)  |
| Archeion Classic Light | Light | The previous built-in light palette          | [theme.json](archeion-classic-light/theme.json) |
| Archeion Sepia         | Light | Warm paper tones with umber text and accents | [theme.json](archeion-sepia/theme.json)         |

One theme colors every window, including book pages. There is no separate Reader
theme.

## Schema version 2

A package is one `theme.json` file in a folder named after its `id`. It contains
colors only: no fonts, icons, sizes, scripts or other files. Archeion never
downloads a schema or runs anything from a package.

```json
{
  "schemaVersion": 2,
  "id": "moon-ink",
  "name": "Moon Ink",
  "author": "Optional",
  "description": "Optional",
  "base": "dark",
  "app": { "accent": "#8FC1E3" },
  "publication": { "link": "#ADD0E9" }
}
```

| Field           | Rule                                                                                                                                                                            |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `schemaVersion` | Must be `2`.                                                                                                                                                                    |
| `id`            | 3–64 lowercase ASCII letters, digits, `.`, `_` or `-`, starting with a letter or digit. Must be a valid Windows folder name. `archeion-dark` and `archeion-light` are reserved. |
| `name`          | 1–80 characters on one line.                                                                                                                                                    |
| `author`        | Optional. 1–80 characters on one line.                                                                                                                                          |
| `description`   | Optional. 1–240 characters on one line.                                                                                                                                         |
| `base`          | `dark` or `light`: the built-in theme that supplies every color the package omits.                                                                                              |
| `app`           | Optional. Application role overrides.                                                                                                                                           |
| `publication`   | Optional. Book page role overrides.                                                                                                                                             |

Colors use `#RRGGBB` or `#RRGGBBAA`. A package must override at least one color.
Unknown fields, unknown roles and any other value are errors. A file larger than
64 KiB is rejected. Low contrast is reported as a warning; it does not make a
package invalid.

**Version policy.** Version 2 is the only native schema. A later incompatible
change takes a new version number, and Archeion rejects versions it does not
know instead of guessing. Import also accepts version 1 packages and translates
them (see below).

### Application roles

`app` accepts these roles, which keep their version 1 names: `canvas`,
`canvasDeep`, `surface`, `surfaceRaised`, `surfaceHover`, `frame`, `sidebar`,
`main`, `mainRaised`, `line`, `lineStrong`, `text`, `textStrong`, `muted`,
`mutedSoft`, `accent`, `accentStrong`, `focus`, `success`, `warning`, `error` and
`info`. Hover, selection, disabled, soft status, destructive and shadow colors
are derived from them and cannot be set directly.

### Publication roles

`publication` accepts `background`, `surface`, `line`, `text`, `strong`, `muted`,
`focus`, `danger`, `link`, `codeBackground` and `selection`. An omitted role
resolves as follows:

| Role                                                           | When omitted                                                             |
| -------------------------------------------------------------- | ------------------------------------------------------------------------ |
| `line`, `strong`, `muted`, `focus`                             | The resolved `line`, `textStrong`, `muted` and `focus` application roles |
| `codeBackground`                                               | The resolved publication `surface`                                       |
| `background`, `surface`, `text`, `danger`, `link`, `selection` | The base theme's publication color                                       |

## Version 1 import

Import accepts valid version 1 packages, including the parent folder's packages,
and translates each into one version 2 theme with a single base:

- `id`, `name`, `author`, `description`, `base` and every `app` color carry over
  unchanged. Every version 1 color key has a native role, so no color is dropped.
- The version 1 Reader palette, its `reader.base` (`dark`, `light` or `sepia`)
  plus its overrides, becomes explicit `publication` roles wherever the native
  resolution would give a different color. Book pages keep their former colors,
  and no separate Reader base remains.
- Import reports two material differences. A package without `reader` colors
  now also colors book pages, from its application colors and base. A package
  whose Reader `surface`, `line`, `muted` or `focus` differed from its
  application colors now shows Reader controls in the application colors.

Archeion keeps the original version 1 file unchanged. Packages that would replace a
built-in theme are rejected.

The five packages above that also exist in version 1 are those translations:
their application and book page colors are identical to the version 1 files.

## Archeion Sepia

Sepia replaces the former Reader-only Sepia palette with a complete theme on the
Light base. It is not a built-in theme or a third base.

- Its book page `background`, `surface`, `line`, `text`, `strong`, `muted`,
  `focus`, `danger`, `link` and `codeBackground` are the former Reader Sepia
  colors.
- Its `selection` is `#DCCBA8` instead of the former `#EDE0C8`, which was nearly
  indistinguishable from the page background.
- Its application colors extend the same warm paper and umber palette, with
  status colors darkened to keep readable contrast on the warm surfaces.

Every package here passes Archeion's contrast checks.
