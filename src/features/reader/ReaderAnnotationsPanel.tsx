import { Download, Search, X } from "lucide-react";
import {
  useCallback,
  useDeferredValue,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { AppSelect } from "../../components/AppSelect";
import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";
import { Input } from "../../components/Input";
import { PrimitiveMenuItem } from "../../components/MenuItem";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from "../../components/ui/dropdown-menu";
import { Tooltip } from "../../components/Tooltip";
import type { Annotation, BookmarkAnnotation, HighlightAnnotation } from "../../types/annotation";
import type { ReaderNavigationState } from "../../types/reader";
import { focusElementIfUsable } from "../../utils/focusRestoration";
import { registerTransientSurface } from "../../utils/transientSurfaceOwnership";
import { ReaderAnnotationActionMenu } from "./ReaderAnnotationActionMenu";
import { ReaderAnnotationList, type ReaderAnnotationListHandle } from "./ReaderAnnotationList";
import type { ReaderAnnotationExportFormat } from "./readerAnnotationExport";
import type { ReaderAnnotationExportResult } from "./readerAnnotationExportFile";
import {
  createReaderAnnotationListModel,
  nextReaderAnnotationRenderLimit,
  READER_ANNOTATION_RENDER_BATCH,
  readerAnnotationSurvivingRowId,
} from "./readerAnnotationListModel";
import type { ReaderAnnotationRecoveryResult } from "./readerAnnotationRecovery";
import type { ReaderHighlightColor } from "./readerHighlights";
import type { ReaderAnnotationSort } from "./readerAnnotations";
import { useReaderSideSurfaceDismiss } from "./readerSideSurfaceDismissal";
import { useReaderAnnotationActionMenu } from "./useReaderAnnotationActionMenu";
import { useReaderAnnotationPanelActions } from "./useReaderAnnotationPanelActions";
import { ReaderSidePanel } from "./ReaderSidePanel";
import { useReaderPanelFocus } from "./useReaderPanelFocus";

const SORT_OPTIONS = [
  { label: "Book order", value: "book-order" },
  { label: "Recently updated", value: "recent" },
] satisfies Array<{ label: string; value: ReaderAnnotationSort }>;

type ReaderAnnotationsPanelProps = {
  active?: boolean;
  annotations: readonly Annotation[];
  currentAnnotationId?: string;
  currentCfi?: string;
  loadStatus: "loading" | "ready" | "error";
  navigation: ReaderNavigationState;
  onClose: () => void;
  onEditNote: (annotation: HighlightAnnotation) => Promise<boolean>;
  onExport: (format: ReaderAnnotationExportFormat) => Promise<ReaderAnnotationExportResult>;
  onNavigate: (annotation: Annotation) => Promise<boolean>;
  onRecolorHighlight: (annotationId: string, color: ReaderHighlightColor) => Promise<boolean>;
  onRecover: (annotation: Annotation) => Promise<ReaderAnnotationRecoveryResult>;
  onReload: () => Promise<boolean>;
  onRemove: (annotation: Annotation) => Promise<boolean>;
  onUpdateBookmarkLabel: (annotation: BookmarkAnnotation, label: string) => Promise<boolean>;
  restoreFocusAnnotationId?: string;
  restoreFocusOnOpen?: boolean;
};

export function ReaderAnnotationsPanel({
  active = true,
  annotations,
  currentAnnotationId,
  currentCfi,
  loadStatus,
  navigation,
  onClose,
  onEditNote,
  onExport,
  onNavigate,
  onRecolorHighlight,
  onRecover,
  onReload,
  onRemove,
  onUpdateBookmarkLabel,
  restoreFocusAnnotationId,
  restoreFocusOnOpen = true,
}: ReaderAnnotationsPanelProps) {
  const panelId = useId();
  const panelRef = useRef<HTMLElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<ReaderAnnotationListHandle>(null);
  const focusInitialTarget = useReaderPanelFocus();
  const returningFromNoteRef = useRef(false);
  const exportTriggerRef = useRef<HTMLButtonElement>(null);
  const [exportHost, setExportHost] = useState<HTMLSpanElement | null>(null);
  const [exportPopup, setExportPopup] = useState<HTMLElement | null>(null);
  const [exportOpen, setExportOpen] = useState(false);
  const closeExportMenu = useCallback((restoreFocus = false) => {
    setExportOpen(false);
    if (restoreFocus) focusElementIfUsable(exportTriggerRef.current);
  }, []);

  useLayoutEffect(() => {
    if (!active || !exportOpen || !exportPopup) return;
    return registerTransientSurface({
      element: exportPopup,
      trigger: exportTriggerRef.current,
      kind: "popover",
      closeOnModalOpen: true,
      dismissOnOutsidePointer: true,
      onDismiss: (reason) => closeExportMenu(reason === "escape"),
    });
  }, [active, closeExportMenu, exportOpen, exportPopup]);
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [sort, setSort] = useState<ReaderAnnotationSort>("book-order");
  const [renderLimit, setRenderLimit] = useState(READER_ANNOTATION_RENDER_BATCH);

  const listModel = useMemo(
    () =>
      createReaderAnnotationListModel({
        annotations,
        chapters: navigation.chapters,
        query: deferredQuery,
        renderLimit,
        sort,
      }),
    [annotations, deferredQuery, navigation.chapters, renderLimit, sort],
  );

  const requestRowFocus = useCallback((annotationId?: string) => {
    listRef.current?.requestActionFocus(annotationId);
  }, []);
  const focusPanelFallback = useCallback(() => {
    const searchInput = searchRef.current;
    if (searchInput?.isConnected && !searchInput.disabled) {
      searchInput.focus({ preventScroll: true });
      if (document.activeElement === searchInput) return;
    }
    panelRef.current?.focus({ preventScroll: true });
  }, []);
  const survivingRowId = useCallback(
    (annotationId: string) =>
      readerAnnotationSurvivingRowId(listModel.visibleAnnotations, annotationId),
    [listModel.visibleAnnotations],
  );
  const actions = useReaderAnnotationPanelActions({
    onClose,
    onEditNote,
    onExport,
    onNavigate,
    onRecolorHighlight,
    onRecover,
    onRemove,
    onUpdateBookmarkLabel,
    requestRowFocus,
    survivingRowId,
  });
  const actionMenu = useReaderAnnotationActionMenu({
    blocked: Boolean(actions.panelAction),
    panelRef,
  });

  useLayoutEffect(() => {
    if (!active) {
      returningFromNoteRef.current = true;
      return;
    }
    if (!restoreFocusOnOpen) return;
    if (panelRef.current?.querySelector("header")?.contains(document.activeElement)) return;
    if (!returningFromNoteRef.current && !restoreFocusAnnotationId) {
      focusInitialTarget(searchRef.current ?? panelRef.current);
      return;
    }
    returningFromNoteRef.current = false;
    const focusedRow = restoreFocusAnnotationId
      ? listRef.current?.focusActionTrigger(restoreFocusAnnotationId)
      : false;
    if (!focusedRow) {
      (searchRef.current ?? panelRef.current)?.focus({
        preventScroll: true,
      });
    }
  }, [active, focusInitialTarget, restoreFocusAnnotationId, restoreFocusOnOpen]);

  function dismissNestedSurface(restoreFocus = true) {
    if (exportOpen) {
      closeExportMenu(restoreFocus);
      return true;
    } else if (actions.editing) {
      actions.cancelBookmarkRename(actions.editing.annotationId, { restoreFocus });
      return true;
    } else if (actions.pendingRemovalId) {
      actions.cancelRemoval(actions.pendingRemovalId, { restoreFocus });
      return true;
    }
    return false;
  }

  useReaderSideSurfaceDismiss(dismissNestedSurface, active, "annotation-detail");

  function resetListTransientState() {
    setRenderLimit(READER_ANNOTATION_RENDER_BATCH);
    actionMenu.close();
    actions.resetTransientState();
  }

  function changeSort(nextSort: ReaderAnnotationSort) {
    resetListTransientState();
    setSort(nextSort);
  }

  function changeQuery(nextQuery: string) {
    resetListTransientState();
    setQuery(nextQuery);
  }

  async function exportAnnotations(format: ReaderAnnotationExportFormat) {
    if (exportOpen) closeExportMenu(true);
    await actions.exportAnnotations(format);
  }

  return (
    <ReaderSidePanel
      accessibleLabel="Annotations"
      ariaBusy={loadStatus === "loading"}
      wide
      closeLabel="Close annotations"
      eyebrow="Reading"
      headerActions={
        <span className="relative" ref={setExportHost}>
          <DropdownMenu
            modal={false}
            open={active && exportOpen}
            onOpenChange={(open, details) => {
              if (
                exportPopup &&
                (details.reason === "outside-press" || details.reason === "escape-key")
              ) {
                details.cancel();
                return;
              }
              setExportOpen(open);
            }}
          >
            <Tooltip content="Export annotations">
              <DropdownMenuTrigger
                aria-label="Export annotations"
                data-reader-annotation-export-trigger=""
                className="inline-grid size-control-compact place-items-center rounded-control border-standard border-solid border-transparent bg-transparent p-0 text-muted transition-select control-enabled:cursor-pointer hover:border-line-strong hover:bg-surface-hover hover:text-text-strong aria-expanded:border-line-strong aria-expanded:bg-surface-raised aria-expanded:text-text-strong control-active:border-line-strong control-active:bg-action-neutral-active control-active:text-text-strong aria-expanded:control-active:bg-action-neutral-active"
                ref={exportTriggerRef}
              >
                <span aria-hidden="true" className="icon-slot icon-slot--compact">
                  <Download />
                </span>
              </DropdownMenuTrigger>
            </Tooltip>
            {active && exportOpen && exportHost ? (
              <DropdownMenuContent
                align="end"
                aria-label="Export annotations"
                container={exportHost}
                ref={setExportPopup}
                sideOffset={6}
              >
                <PrimitiveMenuItem
                  disabled={actions.exportState?.status === "exporting"}
                  onClick={() => void exportAnnotations("markdown")}
                  point={false}
                >
                  Export Markdown
                </PrimitiveMenuItem>
                <PrimitiveMenuItem
                  disabled={actions.exportState?.status === "exporting"}
                  onClick={() => void exportAnnotations("json")}
                  point={false}
                >
                  Export JSON
                </PrimitiveMenuItem>
              </DropdownMenuContent>
            ) : null}
          </DropdownMenu>
        </span>
      }
      hidden={!active}
      id={active ? "reader-annotations" : undefined}
      ignoreReaderShortcuts
      onClose={onClose}
      ref={panelRef}
      tabIndex={-1}
      title="Annotations"
    >
      {actions.exportState ? (
        <div
          className="flex items-center gap-reader-panel-block border-0 border-b border-solid border-reader-line px-reader-panel-inset py-reader-panel-block text-caption-size text-reader-muted data-[status=error]:text-reader-danger data-[status=warning]:text-reader-danger data-[status=success]:text-reader-focus"
          data-status={actions.exportState.status}
          role={actions.exportState.status === "error" ? "alert" : "status"}
        >
          <span className="min-w-0 flex-1">{actions.exportState.message}</span>
          {actions.exportState.status === "error" ? (
            <Button
              onClick={() => void exportAnnotations(actions.exportState!.format)}
              size="compact"
              variant="ghost"
            >
              Retry
            </Button>
          ) : null}
          {actions.exportState.status !== "exporting" ? (
            <IconButton
              label="Dismiss export message"
              onClick={actions.dismissExportState}
              size="compact"
            >
              <X aria-hidden="true" />
            </IconButton>
          ) : null}
        </div>
      ) : null}

      <div className="@container/reader-annotation-tools grid flex-none gap-reader-compact-gap border-0 border-b border-solid border-reader-line px-reader-panel-inset py-reader-panel-edge">
        <div className="grid grid-cols-reader-annotation-tools gap-reader-panel-block reader-annotation-tools-stacked:grid-cols-1">
          <Input
            className="w-full border-reader-line bg-reader-surface text-reader-muted focus-within:border-reader-search-field-focus-line focus-within:bg-reader-field-focus [&_[data-slot=input-group-control]]:text-reader-strong [&_[data-slot=input-group-control]]:placeholder:text-reader-muted"
            icon={<Search aria-hidden="true" />}
            label="Search annotations"
            onChange={(event) => changeQuery(event.currentTarget.value)}
            placeholder="Search annotations"
            ref={searchRef}
            size="standard"
            type="search"
            value={query}
          />
          <AppSelect
            ariaLabel="Sort annotations"
            className="min-w-0 text-reader-text reader-annotation-tools-stacked:w-full
              reader-choice-trigger:border-reader-line reader-choice-trigger:bg-reader-surface reader-choice-trigger:text-reader-text
              reader-choice-trigger:control-hover:border-reader-search-result-line reader-choice-trigger:control-hover:bg-reader-field-focus reader-choice-trigger:control-hover:text-reader-strong
              reader-choice-trigger:aria-expanded:border-reader-search-result-line reader-choice-trigger:aria-expanded:bg-reader-surface reader-choice-trigger:aria-expanded:text-reader-strong
              reader-choice-trigger:aria-expanded:control-hover:bg-reader-surface
              reader-choice-trigger:control-active:border-reader-search-result-line reader-choice-trigger:control-active:bg-reader-setting-active reader-choice-trigger:control-active:text-reader-strong
              reader-choice-trigger:aria-expanded:control-active:bg-reader-setting-active
              reader-choice-popup:border-reader-line reader-choice-popup:bg-reader-overlay
              reader-choice-option:text-reader-muted reader-choice-option:control-active:bg-transparent reader-choice-option:control-active:text-reader-muted
              reader-choice-option:reader-choice-highlighted:not-aria-selected:bg-reader-surface reader-choice-option:reader-choice-highlighted:text-reader-strong
              reader-choice-option:reader-choice-highlighted:not-aria-selected:control-active:bg-reader-surface reader-choice-option:reader-choice-highlighted:control-active:text-reader-strong
              reader-choice-option:aria-selected:bg-reader-setting-selected reader-choice-option:aria-selected:text-reader-strong
              reader-choice-option:aria-selected:control-active:bg-reader-setting-selected reader-choice-option:aria-selected:control-active:text-reader-strong"
            id="reader-annotations-sort"
            onChange={changeSort}
            options={SORT_OPTIONS}
            size="standard"
            value={sort}
          />
        </div>
      </div>

      <ReaderAnnotationList
        annotationCount={annotations.length}
        bookmarkDraftLabel={actions.editing?.draftLabel ?? ""}
        currentAnnotationId={currentAnnotationId}
        currentCfi={currentCfi}
        editingAnnotationId={actions.editing?.annotationId}
        loadStatus={loadStatus}
        menuAnnotationId={actionMenu.menu?.annotation.id}
        model={listModel}
        onCancelBookmarkRename={actions.cancelBookmarkRename}
        onCancelRemoval={actions.cancelRemoval}
        onChangeBookmarkDraftLabel={actions.setBookmarkDraftLabel}
        onFocusFallback={focusPanelFallback}
        onNavigate={(annotation) => void actions.navigate(annotation)}
        onOpenMenu={actionMenu.open}
        onReload={() => void onReload()}
        onRemove={(annotation) => void actions.removeAnnotation(annotation)}
        onSaveBookmarkLabel={(annotation) => void actions.saveBookmarkLabel(annotation)}
        onShowMore={() => setRenderLimit(nextReaderAnnotationRenderLimit)}
        panelAction={actions.panelAction}
        panelId={panelId}
        pendingRemovalId={actions.pendingRemovalId}
        recoveryFeedback={actions.recoveryFeedback}
        ref={listRef}
        rowMutation={actions.rowMutation}
      />

      <ReaderAnnotationActionMenu
        busyAnnotationId={actions.rowMutation?.annotationId}
        menu={actionMenu.menu}
        menuRef={actionMenu.menuRef}
        onBeginBookmarkRename={actions.beginBookmarkRename}
        onBeginRemoval={actions.beginRemoval}
        onClose={actionMenu.close}
        onCopyDetached={(annotation) => void actions.copyDetachedAnnotation(annotation)}
        onEditNote={(annotation) => void actions.editNote(annotation)}
        onEscape={actionMenu.handleEscape}
        onNavigate={(annotation) => void actions.navigate(annotation)}
        onOpenColors={actionMenu.openColors}
        onRecolor={actions.recolorHighlight}
        onRecover={(annotation) => void actions.recoverAnnotation(annotation)}
      />

      {actions.actionError ? (
        <p
          className="m-0 flex-none border-0 border-t border-solid border-reader-annotation-error-line bg-reader-annotation-error px-reader-float-inset py-reader-compact-gap text-center text-caption-size text-reader-danger"
          data-tone="error"
          role="alert"
        >
          {actions.actionError.message}
        </p>
      ) : null}
    </ReaderSidePanel>
  );
}
