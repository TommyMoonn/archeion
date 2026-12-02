import { ReaderOpeningStatus } from "./ReaderOpeningStatus";
import { Tooltip } from "../../components/Tooltip";
import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { ChevronLeft, ChevronRight, X } from "lucide-react";

import type { Annotation, HighlightAnnotation } from "../../types/annotation";
import type { ReaderNavigationState, ReaderSettings, ReaderPresentation } from "../../types/reader";
import {
  canRunReaderWheelTurn,
  getReaderWheelDelta,
  getReaderWheelIntentFromDelta,
  READER_WHEEL_GESTURE_RESET_MS,
  shouldIgnoreReaderWheelEvent,
  type ReaderNavigationIntent,
} from "./readerNavigation";
import { observeReaderStageSize, type ReaderStageSize } from "./readerStageGeometry";
import { readerContentThemeForPresentation, type ReaderContentTheme } from "./readerTheme";
import { IconButton } from "../../components/IconButton";
import { SurfacePresence } from "../../components/SurfacePresence";
import { Alert } from "../../components/ui/alert";
import { ReaderExternalLinkDialog } from "./ReaderExternalLinkDialog";
import { ReaderFootnotePopover } from "./ReaderFootnotePopover";
import { ReaderIllustrationViewer } from "./ReaderIllustrationViewer";
import { ReaderHighlightPalette } from "./ReaderHighlightPalette";
import { ReaderDictionaryPopover } from "./ReaderDictionaryPopover";
import { RenderedAnnotationAdapter } from "./RenderedAnnotationAdapter";
import {
  selectedHighlightColor,
  useHighlightInteractionController,
  type ReaderTextSelection,
} from "./useHighlightInteractionController";
import { useEpubSession, type EpubSessionBridge, type EpubSessionError } from "./useEpubSession";
import { useEpubContentActionController } from "./useEpubContentActionController";
import { useReaderIllustrationExport } from "./useReaderIllustrationExport";
import type { ReaderAnnotationRecoveryResult } from "./readerAnnotationRecovery";
import { normalizeReaderSeekPercentage, type ReaderRelocation } from "./readerLocation";
import type { ReaderSeekMapState } from "./readerSeekMap";
import type { ReaderHighlightColor } from "./readerHighlights";
import type { ResolvedReaderTheme } from "../../themes/domain";
import type { ReaderFileLease } from "./readerFileLease";
import type { ReaderPublicationLayoutCapability, ReaderSessionIdentity } from "./readerSession";
import { readerModeForPublication } from "./readerSettingsCapabilities";
import type { ReaderNavigationHistorySnapshot } from "./readerNavigationHistory";
import { useReaderSideSurfaceDismissRequest } from "./readerSideSurfaceDismissal";
import { ReaderSearchMatchEmphasis } from "./readerSearchMatchEmphasis";
import {
  useReaderPublicationSearch,
  type ReaderPublicationSearchControllerState,
} from "./useReaderPublicationSearch";
import { useReaderDictionaryLookup } from "./useReaderDictionaryLookup";

export type { ReaderTextSelection } from "./useHighlightInteractionController";

export type ReaderSeekPreview = Readonly<{
  chapterLabel?: string;
  percentage: number;
}>;

export type EpubViewerHandle = {
  closePublicationSearch: () => void;
  getNavigationHistorySnapshot: () => ReaderNavigationHistorySnapshot;
  getPublicationSearchState: () => ReaderPublicationSearchControllerState;
  navigateBack: () => Promise<boolean>;
  navigateForward: () => Promise<boolean>;
  navigateToChapter: (chapterId: string) => Promise<boolean>;
  navigateToNavigationItem: (itemId: string) => Promise<boolean>;
  navigateToLocation: (cfi: string) => Promise<boolean>;
  navigateToPublicationSearchResult: (resultId: string) => Promise<boolean>;
  navigateToSeekPercentage: (percentage: number) => Promise<boolean>;
  navigateToSelectedPublicationSearchResult: () => Promise<boolean>;
  next: () => Promise<void>;
  nextPublicationSearchResult: () => Promise<boolean>;
  previousPublicationSearchResult: () => Promise<boolean>;
  previous: () => Promise<void>;
  resolveSeekPreview: (percentage: number) => ReaderSeekPreview | null;
  setPublicationSearchQuery: (query: string) => void;
  resolveAnnotationAnchor: (
    annotation: Annotation,
    attemptRecovery: boolean,
  ) => Promise<ReaderAnnotationRecoveryResult>;
  teardown: () => void;
};

type EpubViewerProps = {
  allowAnnotations?: boolean;
  contentTheme: ReaderContentTheme;
  presentation?: ReaderPresentation;
  fileLease: ReaderFileLease;
  highlights?: readonly HighlightAnnotation[];
  initialCfi?: string;
  interactionBlocked?: boolean;
  externalOpeningStatus?: boolean;
  publicationLayoutCapability: ReaderPublicationLayoutCapability | null;
  onError: (identity: ReaderSessionIdentity, error: EpubSessionError) => void;
  onHighlightInteractionClear?: () => void;
  onHighlightInteractionError?: (message: string) => void;
  onHighlightAnchorInvalid?: (annotationId: string, anchorSignature: string) => Promise<boolean>;
  onKeyDown: (event: KeyboardEvent) => void;
  onLocationChange: (relocation: ReaderRelocation) => void;
  onManageDictionaries?: (focusTarget?: HTMLElement) => void;
  onOpenNote?: (selection: ReaderTextSelection, existingHighlight?: HighlightAnnotation) => void;
  onCreateHighlight?: (
    selection: ReaderTextSelection,
    color: ReaderHighlightColor,
  ) => Promise<boolean>;
  onRecolorHighlight?: (id: string, color: ReaderHighlightColor) => Promise<boolean>;
  onRemoveHighlight?: (id: string) => Promise<boolean>;
  onNavigationChange?: (navigation: ReaderNavigationState) => void;
  onNavigationHistoryChange?: (snapshot: ReaderNavigationHistorySnapshot) => void;
  onPublicationSearchChange?: (state: ReaderPublicationSearchControllerState) => void;
  onPublicationLayoutCapability: (
    identity: ReaderSessionIdentity,
    capability: ReaderPublicationLayoutCapability,
  ) => void;
  onSeekMapChange?: (state: ReaderSeekMapState) => void;
  onReady: (identity: ReaderSessionIdentity) => void;
  readerTheme: ResolvedReaderTheme;
  sessionIdentity: ReaderSessionIdentity;
  settings: ReaderSettings;
};

const EpubViewerComponent = forwardRef<EpubViewerHandle, EpubViewerProps>(function EpubViewer(
  {
    allowAnnotations = true,
    contentTheme: globalContentTheme,
    presentation = "archeion",
    fileLease,
    highlights = [],
    initialCfi,
    interactionBlocked = false,
    externalOpeningStatus = false,
    publicationLayoutCapability,
    onError,
    onHighlightAnchorInvalid,
    onHighlightInteractionClear,
    onHighlightInteractionError,
    onKeyDown,
    onLocationChange,
    onManageDictionaries = () => undefined,
    onOpenNote,
    onCreateHighlight,
    onRecolorHighlight,
    onRemoveHighlight,
    onNavigationChange,
    onNavigationHistoryChange,
    onPublicationSearchChange,
    onPublicationLayoutCapability,
    onSeekMapChange,
    onReady,
    readerTheme,
    sessionIdentity,
    settings,
  },
  ref,
) {
  const contentTheme = useMemo(
    () => readerContentThemeForPresentation(globalContentTheme, presentation),
    [globalContentTheme, presentation],
  );
  const publicationMode = readerModeForPublication(settings.mode, publicationLayoutCapability);
  const viewerRef = useRef<HTMLDivElement>(null);
  const paletteRef = useRef<HTMLDivElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const lastWheelEventAtRef = useRef(Number.NEGATIVE_INFINITY);
  const lastWheelTurnAtRef = useRef(Number.NEGATIVE_INFINITY);
  const wheelDeltaRef = useRef(0);
  const illustrationWasOpenRef = useRef(false);
  const [stageSize, setStageSize] = useState<ReaderStageSize | null>(null);
  const dismissTopmostSurface = useReaderSideSurfaceDismissRequest();
  const clearReaderWheelGesture = useCallback(() => {
    wheelDeltaRef.current = 0;
    lastWheelEventAtRef.current = Number.NEGATIVE_INFINITY;
    lastWheelTurnAtRef.current = Number.NEGATIVE_INFINITY;
  }, []);
  const [searchMatchEmphasis] = useState(() => new ReaderSearchMatchEmphasis());
  const [annotations] = useState(
    () =>
      new RenderedAnnotationAdapter({
        highlights,
        onAnchorInvalid: onHighlightAnchorInvalid,
        onCancelHighlightGesture: () => undefined,
        onHighlightEvent: () => undefined,
      }),
  );

  const bridgeRef = useRef<EpubSessionBridge>({
    onContent: () => undefined,
    onDisplayed: () => undefined,
    onError: () => undefined,
    onLocationChange: () => undefined,
    onNavigationChange: () => undefined,
    onPublicationLayoutCapability: () => undefined,
    onReady: () => undefined,
    onRelocated: () => undefined,
    onRendered: () => undefined,
    onSelected: () => undefined,
    onSessionCreated: () => undefined,
    onSessionEnding: () => undefined,
  });

  const {
    applyContentTheme,
    cancelStageReflow,
    documents: contentDocuments,
    getInteractionSession,
    getNavigationHistorySnapshot,
    getNavigationState,
    getSeekMapState,
    isLoading,
    navigateBack: replayBack,
    navigateForward: replayForward,
    navigateToNavigationItem: displayNavigationItem,
    navigateToLocation: displayLocation,
    navigateToTarget: displayTarget,
    searchPublication,
    subscribeNavigationHistory,
    subscribeSeekMap,
    teardown,
    turn,
  } = useEpubSession({
    bridgeRef,
    containerRef,
    fileLease,
    initialCfi,
    mode: settings.mode,
    sessionIdentity,
    stageSize,
  });

  useLayoutEffect(() => {
    const stage = containerRef.current;
    return stage ? observeReaderStageSize(stage, setStageSize) : undefined;
  }, []);

  useEffect(() => {
    if (!onNavigationHistoryChange) return undefined;

    const publish = () => onNavigationHistoryChange(getNavigationHistorySnapshot());
    publish();
    return subscribeNavigationHistory(publish);
  }, [getNavigationHistorySnapshot, onNavigationHistoryChange, subscribeNavigationHistory]);

  useEffect(() => {
    if (!onSeekMapChange) return undefined;

    const publish = () => onSeekMapChange(getSeekMapState());
    publish();
    return subscribeSeekMap(publish);
  }, [getSeekMapState, onSeekMapChange, subscribeSeekMap]);

  const publicationSearch = useReaderPublicationSearch({
    emphasis: searchMatchEmphasis,
    navigateToTarget: displayTarget,
    searchPublication,
    sessionIdentity,
  });
  const {
    close: closePublicationSearch,
    runtimeEnding: handlePublicationSearchRuntimeEnding,
    runtimeReady: handlePublicationSearchRuntimeReady,
  } = publicationSearch;

  useEffect(() => {
    onPublicationSearchChange?.(publicationSearch.state);
  }, [onPublicationSearchChange, publicationSearch.state]);

  const interaction = useHighlightInteractionController({
    containerRef,
    highlights,
    onCreateHighlight,
    onHighlightInteractionClear,
    onHighlightInteractionError,
    onOpenNote,
    onRecolorHighlight,
    onRemoveHighlight,
    paletteRef,
    registry: contentDocuments,
    viewerRef,
  });
  const {
    busy: highlightBusy,
    choosePaletteOption,
    clearFeedback,
    dismiss,
    gestures,
    handleDocumentRemoved: handleHighlightDocumentRemoved,
    handleEscape: handleHighlightEscape,
    handlePointerDown,
    handleSelection,
    handleSelectionCollapsed,
    menu,
    openNote,
    paletteViewport,
    refreshAnchor,
    resetForSession: resetHighlightSession,
  } = interaction;
  const {
    availabilityFor: dictionaryAvailabilityFor,
    define: defineSelection,
    dismiss: dismissDictionaryLookup,
    handleDocumentRemoved: handleDictionaryDocumentRemoved,
    handleSelectionCollapsed: handleDictionarySelectionCollapsed,
    retry: retryDictionaryLookup,
    state: dictionaryLookupState,
  } = useReaderDictionaryLookup({
    onManageDictionaries,
    selectionOwner: menu,
    sessionIdentity,
  });
  const defineAvailability = menu ? dictionaryAvailabilityFor(menu.selection.selectedText) : null;
  const dictionaryOwner = dictionaryLookupState.selectionOwner;

  useEffect(() => {
    annotations.updateOptions({
      highlights,
      onAnchorInvalid: onHighlightAnchorInvalid,
      onCancelHighlightGesture: gestures.cancel,
      onHighlightEvent: gestures.handle,
    });
    annotations.reconcile();
  }, [annotations, gestures.cancel, gestures.handle, highlights, onHighlightAnchorInvalid]);

  const getContentSession = useCallback(
    () => getInteractionSession()?.content ?? null,
    [getInteractionSession],
  );

  const contentActions = useEpubContentActionController({
    getContentSession,
    navigateToTarget: displayTarget,
    registry: contentDocuments,
    viewerRef,
  });
  const {
    clearFeedback: clearContentActionFeedback,
    confirmExternal,
    dismissExternal,
    dismissFootnote,
    dismissIllustration,
    external: externalLink,
    feedback: contentActionFeedback,
    footnote,
    illustration,
    handleContentClick,
    handleContentKeyDown,
    handleContentPointerDown,
    handleDocumentRemoved: handleContentActionDocumentRemoved,
    handleEscape: handleContentActionEscape,
    handleFootnoteAction,
    handleRelocation: handleContentActionRelocation,
    prepareDocument,
    resetForSession: resetContentActionSession,
  } = contentActions;
  const illustrationExport = useReaderIllustrationExport(illustration?.resource);

  useLayoutEffect(() => {
    const illustrationIsOpen = illustration !== null;
    if (illustrationWasOpenRef.current === illustrationIsOpen) return;
    illustrationWasOpenRef.current = illustrationIsOpen;
    clearReaderWheelGesture();
  }, [clearReaderWheelGesture, illustration]);

  useLayoutEffect(() => {
    // Publish the committed book policy before asynchronous session creation
    // can prepare its first iframe, including replacement and mode remounts.
    bridgeRef.current = {
      onContent: () => undefined,
      onDisplayed: () => {
        annotations.reconcile();
      },
      onError,
      onLocationChange,
      onNavigationChange: (navigation) => onNavigationChange?.(navigation),
      onPublicationLayoutCapability,
      onReady,
      onRelocated: () => {
        dismiss(false);
        dismissDictionaryLookup();
        clearFeedback();
        handleContentActionRelocation();
        dismissExternal(false);
        clearContentActionFeedback();
      },
      onRendered: () => {
        refreshAnchor();
        // epub.js injects durable annotations for this view in its render hook.
        // Reconcile data changes separately; a mount must not rescan all highlights.
      },
      onSelected: handleSelection,
      onSessionCreated: (session) => {
        annotations.setSession(session.annotations);
        searchMatchEmphasis.setSession(session.annotations);
        handlePublicationSearchRuntimeReady();
        applyContentTheme(contentTheme, settings.readingWidth, containerRef.current, presentation);
      },
      onSessionEnding: (reason) => {
        if (reason === "replacement") handlePublicationSearchRuntimeEnding();
        searchMatchEmphasis.setSession(null);
        annotations.setSession(null);
        resetHighlightSession();
        dismissDictionaryLookup();
        resetContentActionSession();
        clearReaderWheelGesture();
      },
    };
  }, [
    annotations,
    applyContentTheme,
    clearContentActionFeedback,
    clearReaderWheelGesture,
    clearFeedback,
    contentDocuments,
    contentTheme,
    presentation,
    dismiss,
    dismissDictionaryLookup,
    dismissExternal,
    handleContentActionRelocation,
    handleSelection,
    onError,
    onLocationChange,
    onNavigationChange,
    onPublicationLayoutCapability,
    onReady,
    handlePublicationSearchRuntimeEnding,
    handlePublicationSearchRuntimeReady,
    refreshAnchor,
    resetContentActionSession,
    resetHighlightSession,
    searchMatchEmphasis,
    settings.readingWidth,
  ]);

  const handleWheel = useCallback(
    (event: WheelEvent) => {
      if (publicationMode !== "paged" || shouldIgnoreReaderWheelEvent(event)) return;

      const deltaY = getReaderWheelDelta(event);
      if (deltaY === null) return;
      event.preventDefault();
      event.stopPropagation();

      const now = performance.now();
      if (now - lastWheelEventAtRef.current > READER_WHEEL_GESTURE_RESET_MS) {
        wheelDeltaRef.current = 0;
      }
      lastWheelEventAtRef.current = now;
      wheelDeltaRef.current += deltaY;
      const intent = getReaderWheelIntentFromDelta(wheelDeltaRef.current);
      if (!intent) return;

      wheelDeltaRef.current = 0;
      if (!canRunReaderWheelTurn(now, lastWheelTurnAtRef.current)) return;
      lastWheelTurnAtRef.current = now;
      void turn(intent);
    },
    [publicationMode, turn],
  );

  const handleRegisteredDocumentRemoved = useCallback(
    (document: Document) => {
      handleHighlightDocumentRemoved(document);
      handleDictionaryDocumentRemoved(document);
      handleContentActionDocumentRemoved(document);
    },
    [
      handleDictionaryDocumentRemoved,
      handleContentActionDocumentRemoved,
      handleHighlightDocumentRemoved,
    ],
  );

  const handleRegisteredPointerDown = useCallback(() => {
    dismissDictionaryLookup();
    handlePointerDown();
  }, [dismissDictionaryLookup, handlePointerDown]);

  const handleRegisteredSelectionCollapsed = useCallback(
    (document: Document) => {
      handleDictionarySelectionCollapsed(document);
      handleSelectionCollapsed(document);
    },
    [handleDictionarySelectionCollapsed, handleSelectionCollapsed],
  );

  const handleRegisteredEscape = useCallback(
    () => dismissTopmostSurface() || handleContentActionEscape() || handleHighlightEscape(),
    [dismissTopmostSurface, handleContentActionEscape, handleHighlightEscape],
  );

  useEffect(() => {
    contentDocuments.updateOptions({
      onContentClick: handleContentClick,
      onContentKeyDown: (event, context) => {
        cancelStageReflow();
        return handleContentKeyDown(event, context);
      },
      onContentPointerDown: (event, context) => {
        cancelStageReflow();
        return handleContentPointerDown(event, context);
      },
      onDocumentRemoved: handleRegisteredDocumentRemoved,
      onDocumentReady: prepareDocument,
      onEscape: () => {
        cancelStageReflow();
        return handleRegisteredEscape();
      },
      onKeyDown,
      onPointerDown: handleRegisteredPointerDown,
      onSelectionCollapsed: handleRegisteredSelectionCollapsed,
      onWheel: publicationMode === "paged" ? handleWheel : undefined,
    });
  }, [
    contentDocuments,
    cancelStageReflow,
    handleContentClick,
    handleContentKeyDown,
    handleContentPointerDown,
    handleRegisteredPointerDown,
    handleRegisteredDocumentRemoved,
    handleRegisteredEscape,
    handleRegisteredSelectionCollapsed,
    handleWheel,
    onKeyDown,
    prepareDocument,
    publicationMode,
  ]);

  useEffect(() => {
    applyContentTheme(contentTheme, settings.readingWidth, containerRef.current, presentation);
  }, [applyContentTheme, contentTheme, settings.readingWidth, presentation]);

  useEffect(() => {
    onNavigationChange?.(getNavigationState());
  }, [getNavigationState, onNavigationChange]);

  useEffect(() => {
    const container = viewerRef.current;
    if (!container || publicationMode !== "paged") return;
    const options: AddEventListenerOptions = { passive: false };
    container.addEventListener("wheel", handleWheel, options);
    return () => container.removeEventListener("wheel", handleWheel, options);
  }, [handleWheel, publicationMode]);

  const prepareNavigation = useCallback(() => {
    dismiss(false);
    dismissDictionaryLookup();
    clearFeedback();
    dismissFootnote(false);
    dismissExternal(false);
    dismissIllustration(false);
    clearContentActionFeedback();
  }, [
    clearContentActionFeedback,
    clearFeedback,
    dismiss,
    dismissDictionaryLookup,
    dismissExternal,
    dismissFootnote,
    dismissIllustration,
  ]);

  const navigateToNavigationItem = useCallback(
    async (itemId: string) => {
      prepareNavigation();
      return displayNavigationItem(itemId);
    },
    [displayNavigationItem, prepareNavigation],
  );
  const navigateToChapter = navigateToNavigationItem;

  const navigateToLocation = useCallback(
    async (cfi: string) => {
      prepareNavigation();
      return displayLocation(cfi);
    },
    [displayLocation, prepareNavigation],
  );

  const resolveSeekTarget = useCallback(
    (percentage: number) => {
      const normalized = normalizeReaderSeekPercentage(percentage / 100);
      const seekMap = getSeekMapState();
      if (normalized === undefined || seekMap.status !== "ready") return null;

      const cfi = seekMap.resolveCfi(normalized);
      if (!cfi) return null;

      const chapterLabel = seekMap.resolveChapterLabel(cfi);
      return {
        cfi,
        preview: Object.freeze({
          ...(chapterLabel ? { chapterLabel } : {}),
          percentage: normalized * 100,
        }) satisfies ReaderSeekPreview,
      };
    },
    [getSeekMapState],
  );

  const resolveSeekPreview = useCallback(
    (percentage: number): ReaderSeekPreview | null =>
      resolveSeekTarget(percentage)?.preview ?? null,
    [resolveSeekTarget],
  );

  const navigateToSeekPercentage = useCallback(
    async (percentage: number) => {
      const seekTarget = resolveSeekTarget(percentage);
      if (!seekTarget) return false;
      prepareNavigation();
      return displayLocation(seekTarget.cfi);
    },
    [displayLocation, prepareNavigation, resolveSeekTarget],
  );

  const navigateBack = useCallback(async () => {
    prepareNavigation();
    return replayBack();
  }, [prepareNavigation, replayBack]);

  const navigateForward = useCallback(async () => {
    prepareNavigation();
    return replayForward();
  }, [prepareNavigation, replayForward]);

  const teardownReader = useCallback(() => {
    closePublicationSearch();
    teardown();
  }, [closePublicationSearch, teardown]);

  const handleClickZone = useCallback(
    (intent: ReaderNavigationIntent) => {
      void turn(intent);
    },
    [turn],
  );

  useImperativeHandle(
    ref,
    () => ({
      closePublicationSearch,
      getNavigationHistorySnapshot,
      getPublicationSearchState: () => publicationSearch.state,
      navigateBack,
      navigateForward,
      navigateToChapter,
      navigateToNavigationItem,
      navigateToLocation,
      navigateToPublicationSearchResult: publicationSearch.navigateResult,
      navigateToSeekPercentage,
      navigateToSelectedPublicationSearchResult: publicationSearch.navigateSelectedResult,
      next: () => turn("forward"),
      nextPublicationSearchResult: publicationSearch.nextResult,
      previous: () => turn("backward"),
      previousPublicationSearchResult: publicationSearch.previousResult,
      resolveAnnotationAnchor: (annotation, attemptRecovery) =>
        annotations.resolveAnnotationAnchor(annotation, attemptRecovery),
      resolveSeekPreview,
      setPublicationSearchQuery: publicationSearch.setQuery,
      teardown: teardownReader,
    }),
    [
      annotations,
      getNavigationHistorySnapshot,
      navigateBack,
      navigateForward,
      navigateToChapter,
      navigateToNavigationItem,
      navigateToLocation,
      navigateToSeekPercentage,
      closePublicationSearch,
      publicationSearch.navigateResult,
      publicationSearch.navigateSelectedResult,
      publicationSearch.nextResult,
      publicationSearch.previousResult,
      publicationSearch.setQuery,
      publicationSearch.state,
      resolveSeekPreview,
      teardownReader,
      turn,
    ],
  );

  return (
    <div
      ref={viewerRef}
      className="epub-viewer group/reader-viewer relative h-auto w-full min-h-0 min-w-0 flex-1 overflow-hidden overscroll-none bg-reader-bg data-[reader-mode=continuous]:overscroll-y-contain"
      data-reader-mode={publicationMode}
      data-reader-theme={readerTheme.base}
    >
      <div
        ref={containerRef}
        className="epub-viewer__stage size-full min-h-0 min-w-0 overflow-hidden overscroll-none group-data-[reader-mode=continuous]/reader-viewer:overscroll-y-contain"
        inert={interactionBlocked}
      />
      {publicationMode === "paged"
        ? (["previous", "next"] as const).map((edge) => {
            const previous = edge === "previous";
            const label = previous ? "Previous page" : "Next page";
            const Chevron = previous ? ChevronLeft : ChevronRight;
            return (
              <Tooltip content={label} key={edge}>
                <button
                  aria-label={label}
                  className={`absolute inset-y-0 z-2 flex w-reader-page-turn cursor-pointer items-center border-0 bg-transparent p-0 keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:-outline-offset-2 ${
                    previous
                      ? "left-0 justify-start pl-reader-page-turn-inset keyboard-navigation:focus-visible:reader-page-turn-previous-shadow"
                      : "right-0 justify-end pr-reader-page-turn-inset keyboard-navigation:focus-visible:reader-page-turn-next-shadow"
                  }`}
                  data-reader-inset-focus=""
                  data-reader-page-turn={edge}
                  inert={interactionBlocked}
                  onClick={() => handleClickZone(previous ? "backward" : "forward")}
                  tabIndex={-1}
                  type="button"
                >
                  <span
                    aria-hidden="true"
                    className={`icon-slot icon-slot--prominent text-reader-page-turn-icon opacity-0 transition-reader-page-turn reader-page-turn-revealed:translate-x-0 reader-page-turn-revealed:opacity-65 ${
                      previous ? "translate-x-motion-small" : "-translate-x-motion-small"
                    }`}
                  >
                    <Chevron />
                  </span>
                </button>
              </Tooltip>
            );
          })
        : null}
      {isLoading && !externalOpeningStatus ? <ReaderOpeningStatus /> : null}
      {footnote ? (
        <ReaderFootnotePopover
          anchorRect={footnote.anchorRect}
          content={footnote.content}
          message={footnote.message}
          onAction={handleFootnoteAction}
          onDismiss={dismissFootnote}
          viewportRect={footnote.viewportRect}
        />
      ) : null}
      <SurfacePresence key={`${sessionIdentity.bookId}:${sessionIdentity.revision}`}>
        {externalLink ? (
          <ReaderExternalLinkDialog
            error={externalLink.error}
            host={externalLink.host}
            onCancel={dismissExternal}
            onConfirm={confirmExternal}
            opening={externalLink.opening}
            url={externalLink.url}
          />
        ) : null}
      </SurfacePresence>
      {illustration ? (
        <ReaderIllustrationViewer
          error={illustration.error}
          loading={illustration.loading}
          onClose={dismissIllustration}
          onSaveImage={() => void illustrationExport.save()}
          resource={illustration.resource}
          saveState={illustrationExport.state}
        />
      ) : null}
      {contentActionFeedback ? (
        <Alert
          className="absolute bottom-reader-float-inset left-1/2 z-11 flex min-h-reader-link-feedback-height max-w-reader-link-feedback -translate-x-1/2 items-center gap-reader-compact-gap rounded-menu border-standard border-solid border-reader-line bg-reader-surface py-reader-panel-gap pr-reader-link-feedback-end pl-reader-link-feedback-start wrap-normal text-reader-text shadow-app-card"
          data-reader-link-feedback=""
          data-tone="error"
          role="status"
        >
          <span className="min-w-0 text-meta-only">{contentActionFeedback}</span>
          <IconButton
            className="flex-none text-reader-muted control-hover:text-reader-muted control-active:text-reader-muted"
            label="Dismiss link message"
            onClick={clearContentActionFeedback}
            size="compact"
          >
            <X aria-hidden="true" />
          </IconButton>
        </Alert>
      ) : null}
      {menu ? (
        <ReaderHighlightPalette
          allowAnnotations={allowAnnotations}
          ref={paletteRef}
          anchorRect={menu.anchorRect}
          busy={highlightBusy}
          defineAvailable={Boolean(defineAvailability?.available)}
          defineBusy={dictionaryLookupState.status === "looking-up"}
          defineLabel={defineAvailability?.label ?? "Define"}
          defineUnavailableReason={defineAvailability?.reason ?? undefined}
          hasAttachedNote={Boolean(menu.existingHighlight?.note?.trim())}
          noteActionLabel={
            menu.existingHighlight
              ? menu.existingHighlight.note?.trim()
                ? "Edit note"
                : "Add note"
              : "Highlight and add note"
          }
          onChoose={choosePaletteOption}
          onDismiss={dismiss}
          onDefine={() => defineSelection(menu)}
          onNote={openNote}
          selectedColor={selectedHighlightColor(menu)}
          viewportRect={paletteViewport}
        />
      ) : null}
      {dictionaryOwner && dictionaryLookupState.status !== "idle" ? (
        <ReaderDictionaryPopover
          anchor={dictionaryOwner.anchor}
          initialAnchorRect={dictionaryOwner.anchorRect}
          onDismiss={dismissDictionaryLookup}
          onRetry={retryDictionaryLookup}
          state={dictionaryLookupState}
          viewerRef={viewerRef}
        />
      ) : null}
    </div>
  );
});

function areEpubViewerPropsEqual(previous: EpubViewerProps, next: EpubViewerProps): boolean {
  return (
    previous.fileLease === next.fileLease &&
    previous.allowAnnotations === next.allowAnnotations &&
    previous.highlights === next.highlights &&
    previous.initialCfi === next.initialCfi &&
    previous.interactionBlocked === next.interactionBlocked &&
    previous.externalOpeningStatus === next.externalOpeningStatus &&
    previous.onError === next.onError &&
    previous.onHighlightAnchorInvalid === next.onHighlightAnchorInvalid &&
    previous.onHighlightInteractionClear === next.onHighlightInteractionClear &&
    previous.onHighlightInteractionError === next.onHighlightInteractionError &&
    previous.onKeyDown === next.onKeyDown &&
    previous.onLocationChange === next.onLocationChange &&
    previous.onManageDictionaries === next.onManageDictionaries &&
    previous.onOpenNote === next.onOpenNote &&
    previous.onCreateHighlight === next.onCreateHighlight &&
    previous.onRecolorHighlight === next.onRecolorHighlight &&
    previous.onRemoveHighlight === next.onRemoveHighlight &&
    previous.onNavigationChange === next.onNavigationChange &&
    previous.onPublicationLayoutCapability === next.onPublicationLayoutCapability &&
    previous.onPublicationSearchChange === next.onPublicationSearchChange &&
    previous.onSeekMapChange === next.onSeekMapChange &&
    previous.onReady === next.onReady &&
    previous.contentTheme === next.contentTheme &&
    previous.presentation === next.presentation &&
    previous.readerTheme === next.readerTheme &&
    previous.publicationLayoutCapability === next.publicationLayoutCapability &&
    previous.sessionIdentity === next.sessionIdentity &&
    previous.settings.mode === next.settings.mode
  );
}

export const EpubViewer = memo(EpubViewerComponent, areEpubViewerPropsEqual);
