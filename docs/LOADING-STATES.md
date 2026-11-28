# Loading and data states

A window or view reveals its content when it can show a real result, a confirmed empty state, or an actionable error. Until then, the surface that owns the wait keeps one indicator in the same place.

## Readiness and ownership

| State                 | What to show                                                                                                                                              |
| --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Unknown               | One indicator for the pending surface. Omit counts, metadata, progress values, and empty messages that depend on the result.                              |
| Ready                 | The available result, including any known counts.                                                                                                         |
| Confirmed empty       | The reason the view is empty and a next action when one is available. An empty archive and a search with no matches have different explanations.          |
| Refreshing            | The last confirmed result for the same archive or view, including a confirmed empty result. Put any progress feedback next to the action that started it. |
| Failed or unavailable | Explain what failed and provide a retry or recovery action when one exists. Keep any same-scope result that is still usable.                              |

- During startup or Ctrl+R, the main window keeps its centered indicator through appearance, archive and route preparation, and the first result of the requested Library view. Library, Favorites, and Folders share the same book and folder snapshot. Series needs that snapshot and its view code. Duplicates and EPUB Issues also need their first analysis result.
- When the user switches archives, retain the presented frame while the destination loads. Keep the old workspace inactive through the handoff. Publish the new archive identity and its data together.
- Reader opens with one indicator while the EPUB and reading position are prepared. Show book and chapter progress once the position is known. Panels and illustrations own their waits when opened from a ready Reader.
- Archive Manager, Settings, Theme Manager, and About keep the native frame in place as their content prepares. A section opened later, such as Dictionaries, owns its own wait. Only show catalog entries as available to install once the installed registry is known.

## Presentation and interaction

- Use the shared `LoadingStatus` for a surface wait. Center it in a stable area, reserve the geometry around it, and give it a screen-reader label. Routine loading uses no visible “Loading …” or “Opening …” copy. Main-window startup may show “Opening Archeion.”
- Keep background updates and optional results local to the control or panel that owns them. Dialog and drawer skeletons may reserve the geometry of a pending form or panel. Use one placeholder treatment for the wait and keep placeholders out of the tab order.
- Honor reduced motion. Preserve the status label and visible indicator when animation is off. Keep unavailable controls out of the tab order and preserve access to Cancel, Back, or recovery where those actions are available.
- Use measured progress when the operation reports it. Use an indeterminate indicator when the total is unknown. Keep useful operation details such as the current phase, the number of items scanned, and cancellation controls when available.

## Verification

- Run `pnpm run lint`. The desktop JSX rule catches static routine loading copy in rendered text and common visible props. Keep labels accessible and cover copy derived from state in behavior tests.
- Hold the scan during initial load and during Ctrl+R. Check that one spinner stays centered, and that counts, folders, and empty messages appear with the ready view. Repeat with a populated archive, an empty archive, and a scan failure.
- Rescan an already shown archive and switch to a different archive. Check that the original result stays in place during a same-archive rescan and that the switch publishes the new identity and matching results together.
- Hold a Reader open, a utility-window load, or a dictionary request. Check intermediate frames, the first real result, failure recovery, keyboard reachability, and reduced motion.
