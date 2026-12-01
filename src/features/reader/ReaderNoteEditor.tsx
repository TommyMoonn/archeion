import { Textarea } from "../../components/ui/textarea";
import { Field, FieldLabel } from "../../components/ui/field";
import { Button as PlainButton } from "../../components/ui/button";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowLeft, Trash2 } from "lucide-react";

import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";
import { useReaderSideSurfaceDismiss } from "./readerSideSurfaceDismissal";
import { ReaderSidePanel } from "./ReaderSidePanel";
import type { ReaderNoteEditorState } from "./useReaderNoteSession";

type ReaderNoteEditorProps = {
  keepsHighlightOnEmptyClose?: boolean;
  onBack: (restoreFocus?: boolean) => void;
  onDelete: () => void;
  onDraftChange: (text: string) => void;
  onRetry: () => void;
  onUnmount: () => void;
  state: ReaderNoteEditorState;
};

export function ReaderNoteEditor({
  keepsHighlightOnEmptyClose = false,
  onBack,
  onDelete,
  onDraftChange,
  onRetry,
  onUnmount,
  state,
}: ReaderNoteEditorProps) {
  const { deleting, errorKind, hasPersistedNote, status, text } = state;
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const editorRef = useRef<HTMLElement>(null);
  const restoreDeleteFocusRef = useRef(false);
  const onUnmountRef = useRef(onUnmount);

  useEffect(() => {
    onUnmountRef.current = onUnmount;
  }, [onUnmount]);

  useEffect(
    () => () => {
      onUnmountRef.current();
    },
    [],
  );

  useLayoutEffect(() => {
    if (confirmingDelete || !restoreDeleteFocusRef.current) return;
    restoreDeleteFocusRef.current = false;
    editorRef.current?.querySelector<HTMLButtonElement>("[data-delete-note-trigger]")?.focus();
  }, [confirmingDelete]);

  const requestBack = useCallback(
    (restoreFocus = true) => {
      if (!deleting) onBack(restoreFocus);
    },
    [deleting, onBack],
  );

  const cancelDeleteConfirmation = useCallback((restoreFocus = true) => {
    restoreDeleteFocusRef.current = restoreFocus;
    setConfirmingDelete(false);
  }, []);

  useReaderSideSurfaceDismiss(
    (restoreFocus = true) => {
      if (deleting) return true;
      if (confirmingDelete) {
        cancelDeleteConfirmation(restoreFocus);
        return true;
      }
      requestBack(restoreFocus);
      return true;
    },
    true,
    "note-editor",
  );

  const statusMessage =
    status === "saving"
      ? "Saving…"
      : status === "saved"
        ? "Saved"
        : status === "restored"
          ? "Draft restored"
          : status === "empty"
            ? "Use Delete note to remove it."
            : status === "error"
              ? errorKind === "delete"
                ? "Note could not be deleted."
                : "Not saved. Retry."
              : keepsHighlightOnEmptyClose && !hasPersistedNote && !text.trim()
                ? "Closing without a note keeps the highlight."
                : "Changes save automatically";
  const canDelete = hasPersistedNote || Boolean(text.trim());

  return (
    <ReaderSidePanel
      ref={editorRef}
      accessibleLabel="Annotation note"
      ariaBusy={deleting}
      className="grid grid-rows-reader-note"
      wide
      eyebrow="Annotations"
      headerLeading={
        <IconButton
          disabled={deleting}
          label="Back to annotations"
          onClick={() => requestBack()}
          size="compact"
        >
          <ArrowLeft aria-hidden="true" />
        </IconButton>
      }
      id="reader-annotations"
      ignoreReaderShortcuts
      title="Note"
      titleId="reader-note-title"
    >
      <Field
        className="block min-h-0 focus-within:bg-reader-note-field keyboard-navigation:has-focus-visible:outline-2 keyboard-navigation:has-focus-visible:outline-solid keyboard-navigation:has-focus-visible:outline-reader-focus keyboard-navigation:has-focus-visible:-outline-offset-2"
        data-reader-note-field=""
      >
        <FieldLabel className="sr-only">Note text</FieldLabel>
        <Textarea
          autoFocus
          aria-describedby="reader-note-status"
          className="h-full min-h-reader-note-area resize-none rounded-none border-0 border-none border-current bg-transparent p-reader-panel-inset text-body-only leading-reader-note text-reader-text outline-0 placeholder:text-reader-muted disabled:cursor-auto"
          data-reader-inset-focus=""
          disabled={deleting}
          onChange={(event) => onDraftChange(event.target.value)}
          placeholder="Write a note…"
          value={text}
        />
      </Field>
      <div
        aria-atomic="true"
        aria-live={status === "error" ? "assertive" : "polite"}
        className="flex min-h-reader-note-status items-center justify-between px-reader-panel-inset text-caption-size text-reader-muted data-[status=error]:text-error"
        data-status={status}
        id="reader-note-status"
        role="status"
      >
        <span>{statusMessage}</span>
        {status === "error" && errorKind === "save" ? (
          <PlainButton
            className="cursor-pointer rounded-none border-0 bg-transparent p-0 font-semibold text-reader-focus"
            onClick={onRetry}
            size={null}
            type="button"
            variant={null}
          >
            Retry
          </PlainButton>
        ) : null}
      </div>
      <footer className="flex min-h-reader-note-footer items-center justify-between gap-reader-compact-gap border-0 border-t border-solid border-reader-line px-reader-compact-gap py-reader-panel-block">
        {confirmingDelete ? (
          <div
            aria-label="Delete note confirmation"
            className="flex flex-1 items-center gap-menu-item-block"
            role="group"
          >
            <span className="me-auto text-caption-size text-reader-muted">Delete this note?</span>
            <Button
              busy={deleting}
              disabled={deleting}
              onClick={onDelete}
              size="compact"
              variant="danger"
            >
              Delete
            </Button>
            <Button
              autoFocus
              disabled={deleting}
              onClick={() => cancelDeleteConfirmation()}
              size="compact"
              variant="ghost"
            >
              Cancel
            </Button>
          </div>
        ) : (
          <Button
            data-delete-note-trigger
            disabled={!canDelete || deleting}
            icon={<Trash2 aria-hidden="true" />}
            onClick={() => setConfirmingDelete(true)}
            size="compact"
            variant="ghost"
          >
            Delete note
          </Button>
        )}
        <span className="text-caption-size text-reader-muted">Plain text · Markdown-friendly</span>
      </footer>
    </ReaderSidePanel>
  );
}
