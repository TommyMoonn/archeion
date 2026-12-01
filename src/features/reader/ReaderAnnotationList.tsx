import { Badge } from "../../components/ui/badge";
import { Button as UiButton } from "../../components/ui/button";
import { Empty } from "../../components/ui/empty";
import { Input as FieldInput } from "../../components/ui/input";
import { Tooltip } from "../../components/Tooltip";
import { Bookmark, Check, Ellipsis, Highlighter, NotebookPen, X } from "lucide-react";
import {
  forwardRef,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";

import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";
import { ReaderPanelSkeleton } from "./ReaderPanelLoadingShells";
import type { Annotation, BookmarkAnnotation } from "../../types/annotation";
import { formatMediumDate } from "../../utils/formatters";
import type { ReaderAnnotationListModel } from "./readerAnnotationListModel";
import { readerAnnotationFocusFallbackId } from "./readerAnnotationListModel";
import { normalizeReaderHighlightColor } from "./readerHighlights";
import { readerAnnotationLabel, readerAnnotationRemovalPrompt } from "./readerAnnotations";
import type {
  ReaderAnnotationPanelAction,
  ReaderAnnotationRecoveryFeedback,
  ReaderAnnotationRowMutation,
} from "./useReaderAnnotationPanelActions";

export type ReaderAnnotationListHandle = {
  focusActionTrigger: (annotationId?: string) => boolean;
  requestActionFocus: (annotationId?: string) => void;
};

type ReaderAnnotationListProps = {
  annotationCount: number;
  bookmarkDraftLabel: string;
  currentAnnotationId?: string;
  currentCfi?: string;
  editingAnnotationId?: string;
  loadStatus: "loading" | "ready" | "error";
  menuAnnotationId?: string;
  model: ReaderAnnotationListModel;
  onCancelBookmarkRename: (annotationId: string) => void;
  onCancelRemoval: (annotationId: string) => void;
  onChangeBookmarkDraftLabel: (label: string) => void;
  onFocusFallback: () => void;
  onNavigate: (annotation: Annotation) => void;
  onOpenMenu: (event: ReactMouseEvent<HTMLButtonElement>, annotation: Annotation) => void;
  onReload: () => void;
  onRemove: (annotation: Annotation) => void;
  onSaveBookmarkLabel: (annotation: BookmarkAnnotation) => void;
  onShowMore: () => void;
  panelAction?: ReaderAnnotationPanelAction;
  panelId: string;
  pendingRemovalId?: string;
  recoveryFeedback?: ReaderAnnotationRecoveryFeedback;
  rowMutation?: ReaderAnnotationRowMutation;
};

export const ReaderAnnotationList = forwardRef<
  ReaderAnnotationListHandle,
  ReaderAnnotationListProps
>(function ReaderAnnotationList(
  {
    annotationCount,
    bookmarkDraftLabel,
    currentAnnotationId,
    currentCfi,
    editingAnnotationId,
    loadStatus,
    menuAnnotationId,
    model,
    onCancelBookmarkRename,
    onCancelRemoval,
    onChangeBookmarkDraftLabel,
    onFocusFallback,
    onNavigate,
    onOpenMenu,
    onReload,
    onRemove,
    onSaveBookmarkLabel,
    onShowMore,
    panelAction,
    panelId,
    pendingRemovalId,
    recoveryFeedback,
    rowMutation,
  },
  forwardedRef,
) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const renameInputRef = useRef<HTMLInputElement>(null);
  const removalConfirmationRef = useRef<HTMLDivElement>(null);
  const actionTriggerRefs = useRef(new Map<string, HTMLButtonElement>());
  const focusRequestRef = useRef<{ annotationId?: string } | undefined>(undefined);

  function focusActionTrigger(annotationId?: string): boolean {
    const availableIds = [...actionTriggerRefs.current.keys()];
    const targetId = readerAnnotationFocusFallbackId(annotationId, availableIds);
    const trigger = targetId ? actionTriggerRefs.current.get(targetId) : undefined;
    trigger?.focus();
    return Boolean(trigger);
  }

  useImperativeHandle(
    forwardedRef,
    () => ({
      focusActionTrigger,
      requestActionFocus(annotationId?: string) {
        focusRequestRef.current = { annotationId };
      },
    }),
    [],
  );

  useLayoutEffect(() => {
    if (editingAnnotationId) {
      renameInputRef.current?.focus();
      return;
    }
    if (pendingRemovalId) {
      removalConfirmationRef.current
        ?.querySelector<HTMLButtonElement>("[data-confirm-annotation-removal]")
        ?.focus();
      return;
    }
    const request = focusRequestRef.current;
    if (!request) return;
    focusRequestRef.current = undefined;
    if (!focusActionTrigger(request.annotationId)) onFocusFallback();
  });

  return (
    <div
      className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-reader-compact-gap pb-reader-float-inset scrollbar-gutter-stable"
      data-reader-annotations-scroll=""
      onKeyDown={handleRowKeyboardNavigation}
      ref={bodyRef}
    >
      {loadStatus === "loading" ? <ReaderPanelSkeleton /> : null}

      {loadStatus === "error" ? (
        <div
          className="flex min-h-reader-panel-message-min flex-col items-center justify-center gap-reader-compact-gap p-reader-panel-message text-center text-reader-muted"
          data-tone="error"
          role="alert"
        >
          <p className="m-0">Annotations could not be loaded.</p>
          <Button onClick={onReload} size="compact" variant="secondary">
            Retry
          </Button>
        </div>
      ) : null}

      {loadStatus === "ready" && annotationCount === 0 ? (
        <AnnotationEmptyState label="No annotations">
          Bookmarks and highlights appear here. Highlights can include notes.
        </AnnotationEmptyState>
      ) : null}

      {loadStatus === "ready" && annotationCount > 0 && model.visibleAnnotations.length === 0 ? (
        <AnnotationEmptyState label="No matches">Try a different search.</AnnotationEmptyState>
      ) : null}

      {loadStatus === "ready" && model.visibleAnnotations.length > 0 ? (
        <div className="grid gap-reader-inset pt-reader-compact-gap">
          {model.groups.map((group) => (
            <section className="grid gap-reader-panel-row-gap" key={group.key}>
              <h3 className="sticky top-0 z-1 m-0 bg-reader-overlay-subtle px-menu-padding pt-reader-panel-message-gap pb-menu-padding text-caption-size font-semibold tracking-reader-annotation-group text-reader-muted">
                {group.label}
              </h3>
              <ol className="m-0 grid list-none gap-reader-panel-row-gap p-0">
                {group.annotations.map((annotation) => {
                  const label = readerAnnotationLabel(annotation);
                  const isBusy = rowMutation?.annotationId === annotation.id;
                  const isPanelActionPending = panelAction?.annotationId === annotation.id;
                  const isNavigationPending =
                    isPanelActionPending && panelAction.kind === "navigate";
                  const isEditing = editingAnnotationId === annotation.id;
                  const isPendingRemoval = pendingRemovalId === annotation.id;
                  const canNavigate = Boolean(
                    annotation.anchorStatus !== "detached" && annotation.cfiRange?.trim(),
                  );
                  const navigationUnavailableReasonId = canNavigate
                    ? undefined
                    : `${panelId}-navigation-${encodeURIComponent(annotation.id)}`;
                  const isCurrent = Boolean(
                    annotation.anchorStatus !== "detached" &&
                    (currentAnnotationId === annotation.id ||
                      (currentCfi?.trim() && annotation.cfiRange?.trim() === currentCfi.trim())),
                  );

                  return (
                    <li data-annotation-row="" key={annotation.id}>
                      <article
                        className={`relative grid grid-cols-reader-annotation-row items-start min-w-0 rounded-control border-standard border-solid transition-input-surface ${isCurrent ? "border-reader-search-result-line bg-reader-search-result-active" : "border-transparent bg-reader-search-result"}`}
                      >
                        {isEditing && annotation.type === "bookmark" ? (
                          <form
                            className="col-span-full grid gap-reader-panel-row-gap p-reader-compact-gap"
                            onSubmit={(event) => {
                              event.preventDefault();
                              onSaveBookmarkLabel(annotation);
                            }}
                          >
                            <label
                              className="text-caption-size font-semibold text-reader-muted"
                              htmlFor={`annotation-label-${annotation.id}`}
                            >
                              Bookmark label
                            </label>
                            <div className="grid grid-cols-reader-annotation-actions gap-menu-padding">
                              <FieldInput
                                standalone
                                className="h-control-compact min-w-0 rounded-control border-standard border-solid border-reader-line bg-reader-bg px-reader-panel-leading font-app-ui text-meta-only text-reader-strong outline-0 keyboard-navigation:focus-visible:border-reader-focus keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:outline-offset-2 keyboard-navigation:focus-visible:ring-2 keyboard-navigation:focus-visible:ring-reader-annotation-rename-focus"
                                data-reader-annotation-focus=""
                                disabled={isBusy}
                                id={`annotation-label-${annotation.id}`}
                                maxLength={80}
                                onChange={(event) =>
                                  onChangeBookmarkDraftLabel(event.currentTarget.value)
                                }
                                ref={renameInputRef}
                                value={bookmarkDraftLabel}
                              />
                              <IconButton
                                aria-busy={isBusy || undefined}
                                disabled={isBusy}
                                label="Save bookmark label"
                                size="compact"
                                type="submit"
                              >
                                <Check aria-hidden="true" />
                              </IconButton>
                              <IconButton
                                disabled={isBusy}
                                label="Cancel bookmark rename"
                                onClick={() => onCancelBookmarkRename(annotation.id)}
                                size="compact"
                              >
                                <X aria-hidden="true" />
                              </IconButton>
                            </div>
                          </form>
                        ) : (
                          <>
                            <UiButton
                              aria-current={isCurrent ? "location" : undefined}
                              aria-describedby={navigationUnavailableReasonId}
                              aria-disabled={!canNavigate || undefined}
                              aria-label={`Go to ${label}`}
                              className="grid min-w-0 gap-reader-panel-row-gap rounded-reader-annotation-target border-0 bg-transparent py-reader-search-result-block pr-reader-panel-block pl-reader-panel-edge text-start text-reader-text hover:not-disabled:bg-reader-search-result-hover hover:not-disabled:text-reader-strong keyboard-navigation:focus-visible:bg-reader-annotation-row-focus keyboard-navigation:focus-visible:text-reader-strong keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:-outline-offset-2 keyboard-navigation:focus-visible:inset-ring-2 keyboard-navigation:focus-visible:inset-ring-reader-focus disabled:cursor-default disabled:opacity-reader-annotation-disabled"
                              data-annotation-row-target
                              data-reader-inset-focus=""
                              disabled={isBusy || isNavigationPending}
                              onClick={(event) => {
                                if (!canNavigate) {
                                  event.preventDefault();
                                  event.stopPropagation();
                                  return;
                                }
                                onNavigate(annotation);
                              }}
                              size={null}
                              type="button"
                              variant={null}
                            >
                              <AnnotationContent annotation={annotation} />
                              {navigationUnavailableReasonId ? (
                                <span className="sr-only" id={navigationUnavailableReasonId}>
                                  This annotation has no saved location.
                                </span>
                              ) : null}
                            </UiButton>
                            <Tooltip content={`Actions for ${label}`}>
                              <UiButton
                                aria-busy={isPanelActionPending || undefined}
                                aria-disabled={panelAction ? true : undefined}
                                aria-expanded={menuAnnotationId === annotation.id}
                                aria-haspopup="menu"
                                aria-label={`Actions for ${label}`}
                                className="inline-grid size-control-compact place-items-center mt-menu-padding mr-reader-panel-gap bg-transparent p-0 text-reader-muted border-transparent transition-select control-enabled:cursor-pointer hover:not-disabled:border-reader-line hover:not-disabled:bg-reader-surface hover:not-disabled:text-reader-strong aria-expanded:border-reader-setting-open aria-expanded:bg-reader-setting-selected aria-expanded:text-reader-strong control-active:border-reader-line control-active:bg-reader-setting-active control-active:text-reader-strong aria-expanded:control-hover:border-reader-setting-open aria-expanded:control-hover:bg-reader-setting-selected aria-expanded:control-active:border-reader-line aria-expanded:control-active:bg-reader-setting-active"
                                data-annotation-menu-trigger
                                disabled={Boolean(rowMutation)}
                                onClick={(event) => {
                                  event.stopPropagation();
                                  onOpenMenu(event, annotation);
                                }}
                                ref={(node) => {
                                  if (node) actionTriggerRefs.current.set(annotation.id, node);
                                  else actionTriggerRefs.current.delete(annotation.id);
                                }}
                                size={null}
                                type="button"
                                variant={null}
                              >
                                <span aria-hidden="true" className="icon-slot">
                                  <Ellipsis />
                                </span>
                              </UiButton>
                            </Tooltip>
                          </>
                        )}

                        {isPendingRemoval ? (
                          <div
                            className="col-span-full grid grid-cols-reader-annotation-actions items-center gap-reader-panel-row-gap border-0 border-t border-solid border-reader-line px-reader-compact-gap py-reader-panel-block text-caption-size text-reader-muted"
                            ref={removalConfirmationRef}
                          >
                            <span>{readerAnnotationRemovalPrompt(annotation)}</span>
                            <Button
                              busy={isBusy}
                              data-confirm-annotation-removal
                              disabled={isBusy}
                              onClick={() => onRemove(annotation)}
                              size="compact"
                              variant="danger"
                            >
                              Remove
                            </Button>
                            <Button
                              disabled={isBusy}
                              onClick={() => onCancelRemoval(annotation.id)}
                              size="compact"
                              variant="ghost"
                            >
                              Cancel
                            </Button>
                          </div>
                        ) : null}

                        {recoveryFeedback?.annotationId === annotation.id ? (
                          <span
                            className="col-span-full block px-reader-compact-gap pb-reader-panel-leading text-caption-size leading-reader-annotation-recovery text-reader-muted data-[status=resolved]:text-reader-focus data-[status=failed]:text-reader-danger data-[status=warning]:text-reader-danger"
                            data-status={recoveryFeedback.status}
                            role={
                              recoveryFeedback.status === "failed" ||
                              recoveryFeedback.status === "warning"
                                ? "alert"
                                : "status"
                            }
                          >
                            {recoveryFeedback.message}
                          </span>
                        ) : null}
                      </article>
                    </li>
                  );
                })}
              </ol>
            </section>
          ))}

          {model.hasMore ? (
            <UiButton
              className="flex w-full min-h-control-standard items-center justify-center gap-reader-panel-row-gap border-reader-line bg-reader-surface text-meta-only text-reader-text hover:border-reader-search-result-line hover:bg-reader-annotation-more-hover hover:text-reader-strong keyboard-navigation:focus-visible:border-reader-search-result-line keyboard-navigation:focus-visible:bg-reader-annotation-more-hover keyboard-navigation:focus-visible:text-reader-strong keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:outline-offset-2"
              data-reader-annotation-focus=""
              onClick={onShowMore}
              size={null}
              type="button"
              variant={null}
            >
              Show more{" "}
              <span className="text-caption-size text-reader-muted">
                {model.remaining} remaining
              </span>
            </UiButton>
          ) : null}
        </div>
      ) : null}
    </div>
  );

  function handleRowKeyboardNavigation(event: ReactKeyboardEvent<HTMLElement>) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    if (!["ArrowDown", "ArrowLeft", "ArrowRight", "ArrowUp", "End", "Home"].includes(event.key)) {
      return;
    }
    const eventTarget = event.target instanceof Element ? event.target : null;
    const control = eventTarget?.closest<HTMLButtonElement>(
      "[data-annotation-row-target], [data-annotation-menu-trigger]",
    );
    if (!control || !bodyRef.current?.contains(control)) return;
    const row = control.closest<HTMLElement>("[data-annotation-row]");
    if (!row) return;

    let destination: HTMLButtonElement | null | undefined;
    if (event.key === "ArrowRight" && control.hasAttribute("data-annotation-row-target")) {
      destination = row.querySelector<HTMLButtonElement>("[data-annotation-menu-trigger]");
    } else if (event.key === "ArrowLeft" && control.hasAttribute("data-annotation-menu-trigger")) {
      destination = row.querySelector<HTMLButtonElement>(
        "[data-annotation-row-target]:not(:disabled)",
      );
    } else if (["ArrowDown", "ArrowUp", "End", "Home"].includes(event.key)) {
      const selector = control.hasAttribute("data-annotation-menu-trigger")
        ? "[data-annotation-menu-trigger]"
        : "[data-annotation-row-target]:not(:disabled)";
      const controls = Array.from(
        bodyRef.current.querySelectorAll<HTMLButtonElement>(selector),
      ).filter((candidate) => !candidate.disabled);
      const currentIndex = controls.indexOf(control);
      if (event.key === "Home") destination = controls[0];
      else if (event.key === "End") destination = controls.at(-1);
      else if (event.key === "ArrowDown") destination = controls[currentIndex + 1];
      else destination = controls[currentIndex - 1];
    }

    if (!destination || destination === control) return;
    event.preventDefault();
    event.stopPropagation();
    destination.focus();
  }
});

function AnnotationContent({ annotation }: { annotation: Annotation }) {
  const label = readerAnnotationLabel(annotation);
  const selectedText = annotation.selectedText?.trim();
  const note = annotation.note?.trim();
  const highlightColor = normalizeReaderHighlightColor(annotation.color);

  return (
    <>
      <span className="flex min-w-0 items-center gap-reader-panel-row-gap text-caption-size font-semibold text-reader-muted">
        <span aria-hidden="true" className="icon-slot icon-slot--compact">
          {annotation.type === "bookmark" ? <Bookmark fill="currentColor" /> : <Highlighter />}
        </span>
        <span className="min-w-0 truncate">{label}</span>
        {annotation.type === "highlight" ? (
          <span
            aria-label={`${highlightColor} highlight`}
            className="size-reader-panel-block flex-none rounded-full border-standard border-solid border-reader-annotation-swatch bg-reader-annotation-yellow data-[color=green]:bg-reader-annotation-green data-[color=blue]:bg-reader-annotation-blue data-[color=rose]:bg-reader-annotation-rose"
            data-color={highlightColor}
            role="img"
          />
        ) : null}
        {annotation.anchorStatus === "detached" ? (
          <Badge
            className="ms-auto rounded-pill border-standard border-solid border-reader-annotation-detached-line bg-reader-annotation-detached px-menu-padding py-reader-toolbar-action-gap font-semibold text-reader-danger whitespace-normal"
            variant="plain"
          >
            Detached
          </Badge>
        ) : null}
      </span>
      {selectedText ? (
        <span className="m-0 line-clamp-3 border-0 border-s-2 border-solid border-reader-annotation-quote ps-reader-panel-leading font-app-ui text-meta-only leading-reader-annotation-quote text-reader-strong">
          {selectedText}
        </span>
      ) : null}
      {note ? (
        <span className="m-0 line-clamp-3 text-caption-size leading-normal text-reader-muted">
          {note}
        </span>
      ) : null}
      {!selectedText && !note && annotation.type !== "bookmark" ? (
        <span className="m-0 line-clamp-3 text-caption-size leading-normal text-reader-muted italic">
          No saved text
        </span>
      ) : null}
      <time
        className="m-0 block text-caption-size text-reader-annotation-date"
        dateTime={annotation.updatedAt}
      >
        Updated {formatMediumDate(annotation.updatedAt)}
      </time>
    </>
  );
}

function AnnotationEmptyState({ children, label }: { children: string; label: string }) {
  return (
    <Empty className="min-h-reader-panel-message-min items-center justify-center gap-reader-panel-message-gap p-reader-panel-message text-center text-reader-muted">
      <NotebookPen
        aria-hidden="true"
        className="size-reader-panel-message-icon"
        strokeWidth={1.5}
      />
      <p className="m-0 mt-reader-panel-gap font-app-display text-title text-reader-strong">
        {label}
      </p>
      <span className="max-w-reader-panel-message-copy text-caption-size leading-normal">
        {children}
      </span>
    </Empty>
  );
}
