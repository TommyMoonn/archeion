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

import { IconButton } from "../../components/IconButton";

export const READER_TOOLBAR_ID = "reader-toolbar";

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
    <header className="reader-toolbar" id={READER_TOOLBAR_ID} ref={toolbarRef}>
      <button
        aria-label={backLabel}
        className="reader-toolbar__back"
        onClick={onBack}
        type="button"
      >
        <span aria-hidden="true" className="icon-slot">
          <ArrowLeft />
        </span>
        <span>{standalone || temporary ? "Close" : "Back"}</span>
      </button>
      <div className="reader-toolbar__chapter-navigation">
        {hasChapterNavigation ? (
          <IconButton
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
          <span aria-hidden="true" className="reader-toolbar__chapter-spacer" />
        )}
        <div className="reader-toolbar__identity">
          <p aria-live="polite" title={chapterTitle ?? title}>
            {chapterTitle ?? title}
          </p>
          <span
            data-error={progressSaveFailed || closeFailed || undefined}
            role={closeFailed ? "alert" : undefined}
            title={statusLabel}
          >
            {statusLabel}
          </span>
        </div>
        {hasChapterNavigation ? (
          <IconButton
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
          <span aria-hidden="true" className="reader-toolbar__chapter-spacer" />
        )}
      </div>
      <div className="reader-toolbar__navigation">
        <IconButton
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
        <span className="reader-toolbar__divider" />
        <IconButton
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
        <span className="reader-toolbar__divider" />
        <IconButton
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
      className="reader-toolbar-toggle"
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
