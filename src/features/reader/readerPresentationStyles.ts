export const readerPageClass =
  "reader-page relative flex h-full flex-col overflow-hidden overscroll-none bg-reader-bg text-reader-text reader-header-clearance";

export const readerStageClass = "relative flex min-h-0 min-w-0 flex-1 overflow-hidden bg-reader-bg";

export const readerSurfaceButtonClass =
  "border-reader-line bg-reader-surface text-reader-strong control-hover:text-reader-strong control-active:border-reader-line control-active:bg-reader-surface control-active:text-reader-strong";

// Both adapters portal under their own root, so these slot styles also reach the open popup.
export const readerAppearanceControlClass = [
  "w-full text-reader-text",
  "reader-choice-trigger:border-reader-line reader-choice-trigger:bg-reader-surface reader-choice-trigger:text-reader-text",
  "reader-choice-trigger:control-hover:border-reader-line reader-choice-trigger:control-hover:bg-reader-setting-hover",
  "reader-choice-trigger:aria-expanded:border-reader-setting-open reader-choice-trigger:aria-expanded:bg-reader-surface reader-choice-trigger:aria-expanded:text-reader-strong",
  "reader-choice-trigger:aria-expanded:control-hover:border-reader-setting-open reader-choice-trigger:aria-expanded:control-hover:bg-reader-surface",
  "reader-choice-trigger:control-active:border-reader-line reader-choice-trigger:control-active:bg-reader-setting-active reader-choice-trigger:not-aria-expanded:control-active:text-reader-text",
  "reader-choice-trigger:aria-expanded:control-active:border-reader-setting-open reader-choice-trigger:aria-expanded:control-active:bg-reader-setting-active",
  "reader-choice-popup:border-reader-line reader-choice-popup:bg-reader-bg",
  "reader-choice-option:text-reader-muted reader-choice-option:control-active:bg-transparent reader-choice-option:control-active:text-reader-muted",
  "reader-choice-option:reader-choice-highlighted:not-aria-selected:bg-reader-surface reader-choice-option:reader-choice-highlighted:text-reader-strong",
  "reader-choice-option:reader-choice-highlighted:not-aria-selected:control-active:bg-reader-surface reader-choice-option:reader-choice-highlighted:control-active:text-reader-strong",
  "reader-choice-option:aria-selected:bg-reader-setting-selected reader-choice-option:aria-selected:text-reader-strong reader-choice-option:aria-selected:control-active:bg-reader-setting-selected reader-choice-option:aria-selected:control-active:text-reader-strong",
].join(" ");
