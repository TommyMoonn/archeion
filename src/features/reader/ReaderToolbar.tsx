import {
  ArrowLeft,
  Bookmark,
  BookMarked,
  ChevronsLeft,
  ChevronsRight,
  List,
  PanelTopClose,
  PanelTopOpen,
  Redo2,
  Search,
  Undo2,
  ALargeSmall,
} from "lucide-react";
import type { MouseEventHandler, Ref } from "react";

import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";

export const READER_TOOLBAR_ID = "reader-toolbar";

const readerChromeHoverClass =
  "text-reader-muted control-hover:bg-reader-surface control-hover:text-reader-strong";
const toolbarIconClass = `${readerChromeHoverClass} control-active:bg-reader-chrome-active control-active:text-reader-strong`;
const toolbarSelectionClass = `${toolbarIconClass} aria-expanded:bg-reader-chrome-selected aria-expanded:text-reader-strong aria-pressed:bg-reader-chrome-selected aria-pressed:text-reader-strong`;
const toolbarDividerClass =
  "mx-reader-copy my-reader-toolbar-divider-block h-reader-toolbar-divider w-reader-toolbar-action-gap bg-reader-line";

export type StandaloneCloseStatus = "closing" | "save-failed" | "close-failed";

type ReaderToolbarProps = {
  temporary?: boolean;
  standalone?: boolean;
  closeStatus?: StandaloneCloseStatus;
  chapterProgress?: number;
  chapterTitle?: string;
  hasChapterNavigation: boolean;
  historyBackAriaKeyShortcuts?: string;
  historyBackDisabled: boolean;
  historyForwardAriaKeyShortcuts?: string;
  historyForwardDisabled: boolean;
  bookmarkActive: boolean;
  bookmarkAriaKeyShortcuts?: string;
  bookmarkBusy: boolean;
  bookmarkToggleDisabled: boolean;
  bookmarkToggleDisabledReason?: string;
  annotationsAriaKeyShortcuts?: string;
  annotationsOpen: boolean;
  nextChapterDisabled: boolean;
  backLabel: string;
  onBack: () => void;
  onHistoryBack: () => void;
  onHistoryForward: () => void;
  onAnnotations: () => void;
  onToggleBookmark: () => void;
  onNextChapter: () => void;
  onPreviousChapter: () => void;
  onSearch: () => void;
  onSettings: () => void;
  onNavigation: () => void;
  percentage?: number;
  previousChapterDisabled: boolean;
  progressSaveFailed: boolean;
  title: string;
  searchAriaKeyShortcuts?: string;
  settingsAriaKeyShortcuts?: string;
  navigationAriaKeyShortcuts?: string;
  toolbarRef?: Ref<HTMLElement>;
  searchButtonRef?: Ref<HTMLButtonElement>;
  settingsButtonRef?: Ref<HTMLButtonElement>;
  navigationButtonRef?: Ref<HTMLButtonElement>;
  navigationOpen: boolean;
  searchOpen: boolean;
  settingsOpen: boolean;
  annotationButtonRef?: Ref<HTMLButtonElement>;
};

export function ReaderToolbar({
  temporary = false,
  standalone = false,
  closeStatus,
  chapterProgress,
  chapterTitle,
  hasChapterNavigation,
  historyBackAriaKeyShortcuts,
  historyBackDisabled,
  historyForwardAriaKeyShortcuts,
  historyForwardDisabled,
  bookmarkActive,
  bookmarkAriaKeyShortcuts,
  bookmarkBusy,
  bookmarkToggleDisabled,
  bookmarkToggleDisabledReason,
  annotationsAriaKeyShortcuts,
  annotationsOpen,
  nextChapterDisabled,
  backLabel,
  onBack,
  onHistoryBack,
  onHistoryForward,
  onAnnotations,
  onToggleBookmark,
  onNextChapter,
  onPreviousChapter,
  onSearch,
  onSettings,
  onNavigation,
  percentage,
  previousChapterDisabled,
  progressSaveFailed,
  title,
  searchAriaKeyShortcuts,
  settingsAriaKeyShortcuts,
  toolbarRef,
  navigationAriaKeyShortcuts,
  searchButtonRef,
  settingsButtonRef,
  navigationButtonRef,
  navigationOpen,
  searchOpen,
  settingsOpen,
  annotationButtonRef,
}: ReaderToolbarProps) {
  const positionLabel =
    percentage === undefined
      ? undefined
      : chapterProgress === undefined
        ? `Book ${percentage.toFixed(1)}%`
        : `Chapter ${chapterProgress}% · Book ${percentage.toFixed(1)}%`;
  const closeFailed = closeStatus === "save-failed" || closeStatus === "close-failed";
  const statusLabel =
    closeStatus === "closing"
      ? "Closing Reader…"
      : closeStatus === "save-failed"
        ? "Could not save changes. Try closing again."
        : closeStatus === "close-failed"
          ? "Could not close Reader. Try again."
          : positionLabel === undefined
            ? temporary
              ? "Temporary"
              : undefined
            : temporary
              ? `Temporary · ${positionLabel}`
              : progressSaveFailed
                ? `Not saved · ${positionLabel}`
                : positionLabel;

  return (
    <header
      className="grid min-h-reader-toolbar-min grid-cols-reader-toolbar items-center gap-control-gap border-be-standard border-reader-toolbar-border bg-reader-bg ps-reader-toolbar-edge pe-with-reader-toggle-reader-toolbar-edge reader-toolbar-narrow:grid-cols-reader-toolbar-narrow reader-toolbar-narrow:gap-reader-toolbar-chapter-gap reader-toolbar-narrow:ps-reader-toolbar-tight-edge reader-toolbar-narrow:pe-with-reader-toggle-reader-toolbar-tight-edge reader-toolbar-tight:grid-cols-reader-toolbar-tight reader-toolbar-tight:ps-reader-compact-gap reader-toolbar-tight:pe-with-reader-toggle-reader-compact-gap"
      id={READER_TOOLBAR_ID}
      ref={toolbarRef}
    >
      <Button
        aria-label={backLabel}
        className={`${toolbarIconClass} cursor-pointer justify-start justify-self-start gap-reader-toolbar-back-gap border-0 px-reader-compact-gap text-body-only font-semibold leading-inherit transition-icon-action border-current control-hover:border-current control-active:border-current focus-visible:bg-reader-surface focus-visible:text-reader-strong reader-toolbar-narrow:w-control-standard reader-toolbar-narrow:px-0 reader-toolbar-narrow:*:data-[slot=button-label]:hidden`}
        icon={<ArrowLeft />}
        onClick={onBack}
        size="standard"
        variant="ghost"
      >
        {standalone || temporary ? "Close" : "Back"}
      </Button>
      <div className="grid w-full grid-cols-reader-chapter-navigation items-center gap-reader-toolbar-chapter-gap">
        {hasChapterNavigation ? (
          <IconButton
            className={toolbarIconClass}
            disabled={previousChapterDisabled}
            disabledReason="You are at the first chapter"
            label="Previous chapter"
            onClick={onPreviousChapter}
            size="compact"
            tooltip={previousChapterDisabled ? "You are at the first chapter" : "Previous chapter"}
            tooltipPlacement="bottom"
          >
            <ChevronsLeft aria-hidden="true" />
          </IconButton>
        ) : (
          <span aria-hidden="true" className="size-control-compact" />
        )}
        <div className="min-w-0 text-center">
          <p
            aria-live="polite"
            className="m-0 max-w-full truncate text-body-only font-semibold text-reader-text"
            title={chapterTitle ?? title}
          >
            {chapterTitle ?? title}
          </p>
          <span
            className="mt-reader-copy block truncate text-caption-size text-reader-muted tabular-nums data-error:text-reader-danger"
            data-error={progressSaveFailed || closeFailed || undefined}
            role={closeFailed ? "alert" : undefined}
            title={statusLabel}
          >
            {statusLabel}
          </span>
        </div>
        {hasChapterNavigation ? (
          <IconButton
            className={toolbarIconClass}
            disabled={nextChapterDisabled}
            disabledReason="You are at the final chapter"
            label="Next chapter"
            onClick={onNextChapter}
            size="compact"
            tooltip={nextChapterDisabled ? "You are at the final chapter" : "Next chapter"}
            tooltipPlacement="bottom"
          >
            <ChevronsRight aria-hidden="true" />
          </IconButton>
        ) : (
          <span aria-hidden="true" className="size-control-compact" />
        )}
      </div>
      <div className="flex justify-self-end gap-reader-toolbar-action-gap reader-toolbar-tight:min-w-0 reader-toolbar-tight:max-w-full reader-toolbar-tight:overflow-x-auto reader-toolbar-tight:overscroll-inline-contain reader-toolbar-tight:scrollbar-thin">
        <IconButton
          className={toolbarIconClass}
          aria-keyshortcuts={historyBackAriaKeyShortcuts}
          disabled={historyBackDisabled}
          disabledReason="No earlier Reader location"
          label="Back in reading history"
          onClick={onHistoryBack}
          size="compact"
          tooltip={historyBackDisabled ? "No earlier Reader location" : "Back in reading history"}
          tooltipPlacement="bottom"
        >
          <Undo2 aria-hidden="true" />
        </IconButton>
        <IconButton
          className={toolbarIconClass}
          aria-keyshortcuts={historyForwardAriaKeyShortcuts}
          disabled={historyForwardDisabled}
          disabledReason="No later Reader location"
          label="Forward in reading history"
          onClick={onHistoryForward}
          size="compact"
          tooltip={
            historyForwardDisabled ? "No later Reader location" : "Forward in reading history"
          }
          tooltipPlacement="bottom"
        >
          <Redo2 aria-hidden="true" />
        </IconButton>
        <span className={toolbarDividerClass} />
        <IconButton
          className={toolbarSelectionClass}
          aria-controls="reader-find-in-book"
          aria-keyshortcuts={searchAriaKeyShortcuts}
          aria-expanded={searchOpen}
          label="Find in book"
          onClick={onSearch}
          ref={searchButtonRef}
          size="compact"
          tooltip="Find in book"
          tooltipPlacement="bottom"
        >
          <Search aria-hidden="true" />
        </IconButton>
        <IconButton
          className={toolbarSelectionClass}
          aria-controls="reader-publication-navigation"
          aria-keyshortcuts={navigationAriaKeyShortcuts}
          aria-expanded={navigationOpen}
          label="Book navigation"
          onClick={onNavigation}
          ref={navigationButtonRef}
          size="compact"
          tooltip="Book navigation"
          tooltipPlacement="bottom"
        >
          <List aria-hidden="true" />
        </IconButton>
        {!temporary ? (
          <>
            <IconButton
              className={toolbarSelectionClass}
              aria-controls="reader-annotations"
              aria-keyshortcuts={annotationsAriaKeyShortcuts}
              aria-expanded={annotationsOpen}
              label="Annotations"
              onClick={onAnnotations}
              ref={annotationButtonRef}
              size="compact"
              tooltip="Annotations"
              tooltipPlacement="bottom"
            >
              <BookMarked aria-hidden="true" />
            </IconButton>
            <IconButton
              className={toolbarSelectionClass}
              aria-keyshortcuts={bookmarkAriaKeyShortcuts}
              aria-pressed={bookmarkActive}
              aria-busy={bookmarkBusy || undefined}
              disabled={bookmarkToggleDisabled}
              disabledReason={bookmarkToggleDisabledReason}
              label="Bookmark"
              onClick={onToggleBookmark}
              size="compact"
              tooltip={
                bookmarkToggleDisabledReason ??
                (bookmarkActive ? "Remove bookmark" : "Add bookmark")
              }
              tooltipPlacement="bottom"
            >
              <Bookmark aria-hidden="true" fill={bookmarkActive ? "currentColor" : "none"} />
            </IconButton>
          </>
        ) : null}
        <span className={toolbarDividerClass} />
        <IconButton
          className={toolbarSelectionClass}
          aria-keyshortcuts={settingsAriaKeyShortcuts}
          aria-controls="reader-settings"
          aria-expanded={settingsOpen}
          label="Reader settings"
          onClick={onSettings}
          ref={settingsButtonRef}
          size="compact"
          tooltip="Reader settings"
          tooltipPlacement="bottom"
        >
          <ALargeSmall aria-hidden="true" />
        </IconButton>
      </div>
    </header>
  );
}

type ReaderToolbarVisibilityToggleProps = {
  disabled?: boolean;
  expanded: boolean;
  onToggle: MouseEventHandler<HTMLButtonElement>;
};

export function ReaderToolbarVisibilityToggle({
  disabled,
  expanded,
  onToggle,
}: ReaderToolbarVisibilityToggleProps) {
  const label = expanded ? "Hide Reader toolbar" : "Show Reader toolbar";

  return (
    <IconButton
      aria-controls={READER_TOOLBAR_ID}
      aria-expanded={expanded}
      className={`${readerChromeHoverClass} absolute end-reader-toolbar-tight-edge top-reader-toolbar-toggle z-6 focus-visible:bg-reader-surface focus-visible:text-reader-strong control-active:control-hover:bg-reader-surface control-active:control-hover:text-reader-strong control-active:focus-visible:bg-reader-surface control-active:focus-visible:text-reader-strong`}
      disabled={disabled}
      label={label}
      onClick={onToggle}
      size="compact"
      tooltip={label}
      tooltipPlacement="bottom"
    >
      {expanded ? (
        <PanelTopClose aria-hidden="true" strokeWidth={2.1} />
      ) : (
        <PanelTopOpen aria-hidden="true" strokeWidth={2.1} />
      )}
    </IconButton>
  );
}
