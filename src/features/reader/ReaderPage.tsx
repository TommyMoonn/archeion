import { statusActionsClass } from "../../components/statusStyles";
import { Alert } from "../../components/ui/alert";
import { Button as UiButton } from "../../components/ui/button";
import { StatusPage } from "../../components/StatusPage";
import { BookOpenText, X } from "lucide-react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  useLoaderData,
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";

import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";
import { MAIN_CONTENT_ID } from "../../components/SkipLink";

import { canonicalReaderRoute } from "../../app/navigationState";
import {
  readerReturnAccessibleLabel,
  readerReturnContextFromState,
  readerReturnNavigation,
} from "../../app/readerReturnContext";
import { useReaderArchiveSession } from "../archive/readerArchiveSession";
import { useOptionalLibraryStorage } from "../../storage/useLibraryStorage";
import { appPreferencesStore } from "../../stores/appPreferencesStore";
import type { Book } from "../../types/book";
import type { Annotation } from "../../types/annotation";
import { bookTitle } from "../../utils/bookDisplay";
import { type ReaderNavigationState, type ReaderSettings } from "../../types/reader";
import {
  closeStandaloneReaderWindow,
  readExternalReaderEpub,
  type ExternalReaderRequest,
} from "./externalReaderSource";
import { EpubViewer, type EpubViewerHandle } from "./EpubViewer";
import { deriveReaderChapterSequence } from "./readerChapterChrome";
import { createLoadingReaderNavigationState } from "./readerNavigationState";
import {
  EMPTY_READER_LOCATION,
  type ReaderLocation,
  type ReaderRelocation,
  normalizeReaderLocation,
} from "./readerLocation";
import {
  createReaderSessionController,
  createReaderSessionKey,
  type ReaderSessionIdentity,
} from "./readerSession";
import type { EpubSessionError } from "./useEpubSession";
import type { ReaderSeekMapState } from "./readerSeekMap";
import { createReaderProgressController } from "./readerProgressController";
import { ReaderProgressBar } from "./ReaderProgressBar";
import { ReaderNextVolumePrompt } from "./ReaderNextVolumePrompt";
import { ReaderSettingsPanel } from "./ReaderSettingsPanel";
import {
  ReaderToolbar,
  ReaderToolbarVisibilityToggle,
  type StandaloneCloseStatus,
} from "./ReaderToolbar";
import { LazyReaderAnnotationsPanel } from "./LazyReaderAnnotationsPanel";
import { useReaderAnnotations } from "./useReaderAnnotations";
import { useReaderHighlights } from "./useReaderHighlights";
import { ReaderNoteEditor } from "./ReaderNoteEditor";
import { isReaderKeyboardCommandEligible, isReaderShortcutTargetBlocked } from "./readerNavigation";
import {
  EMPTY_READER_NAVIGATION_HISTORY_SNAPSHOT,
  type ReaderNavigationHistorySnapshot,
} from "./readerNavigationHistory";
import type { ReaderAnnotationRecoveryResult } from "./readerAnnotationRecovery";
import { useReaderSeriesContinuation } from "./useReaderSeriesContinuation";
import { LazyReaderNavigationPanel } from "./LazyReaderNavigationPanel";
import { LazyReaderSearchPanel } from "./LazyReaderSearchPanel";
import type { ReaderPublicationSearchControllerState } from "./useReaderPublicationSearch";

import { ariaKeyShortcut, commandDefinitions } from "../commands/commandBindings";
import { useQuickActions, useRegisterQuickActions } from "../quick-actions/QuickActionsContext";
import {
  QUICK_ACTION_SEARCH_BOOKS_REQUEST,
  type QuickActionRegistration,
} from "../quick-actions/quickActions";
import { useReaderControlledTransitions } from "./useReaderControlledTransitions";
import { useReaderSideSurface } from "./useReaderSideSurface";
import { useReaderToolbarVisibility } from "./useReaderToolbarVisibility";
import { ReaderSideDrawer } from "./ReaderSideDrawer";
import { ReaderSideSurfaceDismissContext } from "./readerSideSurfaceDismissal";
import {
  readerNoteTargetAnnotationId,
  useReaderNoteSession,
  type ReaderNoteTarget,
} from "./useReaderNoteSession";
import { useReaderAnnotationRecovery } from "./useReaderAnnotationRecovery";
import { useReaderAnnotationNavigation } from "./useReaderAnnotationNavigation";
import { useReaderAnnotationExport } from "./useReaderAnnotationExport";
import { appearanceRuntime } from "../../themes/appearanceRuntimeInstance";
import { readerThemeCssProperties } from "../../themes/themeCssVariables";
import { useThemeCatalogEntries } from "../themes/useThemeCatalogEntries";
import { useReaderSource } from "./useReaderFileLoad";
import { createReaderAppearanceController } from "./readerAppearanceController";
import { readerModeForPublication } from "./readerSettingsCapabilities";
import { createReaderPresentationController } from "./readerPresentationController";
import {
  temporaryReaderStorage,
  createTemporaryReaderPresentationController,
} from "./temporaryReaderStorage";
import { useReaderPanelPrewarm } from "./useReaderPanelPrewarm";
import { ReaderOpeningStatus } from "./ReaderOpeningStatus";
import {
  readerPageClass,
  readerStageClass,
  readerSurfaceButtonClass,
} from "./readerPresentationStyles";
import { ReaderExitPresentation } from "./ReaderExitPresentation";
import { ReaderExitFrameContext } from "../../app/readerExitFrame";

const INITIAL_PUBLICATION_SEARCH_STATE: ReaderPublicationSearchControllerState = Object.freeze({
  error: null,
  query: "",
  requestRevision: 0,
  results: Object.freeze([]),
  selectedResult: null,
  status: "idle",
  truncated: false,
});

export function ReaderRoute() {
  const { bookId } = useParams();
  const [searchParams] = useSearchParams();
  const startMode = searchParams.get("start") === "beginning" ? "beginning" : "resume";

  return <ReaderPage key={createReaderSessionKey(bookId, startMode)} />;
}

export function ReaderPage({
  externalSession,
  managedBook,
}: {
  externalSession?: ExternalReaderRequest;
  managedBook?: Book;
}) {
  const standalone = Boolean(externalSession);
  const temporary = standalone && !managedBook;
  const loadedBook = useLoaderData() as Book | undefined;
  const book = managedBook ?? loadedBook;
  const bookId = temporary ? undefined : book?.id;
  const navigate = useNavigate();
  const setExitFrame = useContext(ReaderExitFrameContext)?.setFrame;
  const routerLocation = useLocation();
  const archiveSession = useReaderArchiveSession();
  const [searchParams] = useSearchParams();
  const startFromBeginning = searchParams.get("start") === "beginning";
  const managedStorage = useOptionalLibraryStorage();
  if (!temporary && !managedStorage) throw new Error("LibraryStorageProvider is missing.");
  const storage = managedStorage ?? temporaryReaderStorage;
  const { getCommandBinding, handleKeyboardEvent, openSettings } = useQuickActions();
  const focusSearchAriaKeyShortcuts = ariaKeyShortcut(
    getCommandBinding(commandDefinitions.focusSearch.id),
  );
  const archiveRootPath = temporary ? null : archiveSession.rootPath;
  const externalSource = useMemo(
    () =>
      externalSession
        ? {
            requestKey: externalSession.token,
            load: () => readExternalReaderEpub(externalSession.token),
          }
        : undefined,
    [externalSession],
  );
  const [appearanceController] = useState(() =>
    createReaderAppearanceController({
      preferences: appPreferencesStore,
      runtime: appearanceRuntime,
    }),
  );
  const appearance = useSyncExternalStore(
    appearanceController.subscribe,
    appearanceController.getSnapshot,
    appearanceController.getSnapshot,
  );
  const settings = appearance.settings;
  const presentationController = useMemo(
    () =>
      temporary
        ? createTemporaryReaderPresentationController()
        : createReaderPresentationController(storage, bookId ?? null),
    [storage, bookId, temporary],
  );
  const bookPresentation = useSyncExternalStore(
    presentationController.subscribe,
    presentationController.getSnapshot,
    presentationController.getSnapshot,
  );
  const readerTheme = appearance.readerTheme;
  const themeCatalog = useThemeCatalogEntries(true);
  const readerThemeStyle = useMemo(() => readerThemeCssProperties(readerTheme), [readerTheme]);
  const viewerRef = useRef<EpubViewerHandle>(null);
  const readerMainRef = useRef<HTMLElement>(null);
  const readerToolbarRef = useRef<HTMLElement>(null);
  const mountedRef = useRef(true);
  const [progressSaveFailed, setProgressSaveFailed] = useState(false);
  const standaloneClosePending = useRef(false);
  const [standaloneCloseStatus, setStandaloneCloseStatus] = useState<StandaloneCloseStatus>();
  const [readerReady, setReaderReady] = useState(false);
  const [navigationState, setNavigationState] = useState<ReaderNavigationState>(() =>
    createLoadingReaderNavigationState(),
  );
  const [navigationHistory, setNavigationHistory] = useState<ReaderNavigationHistorySnapshot>(
    EMPTY_READER_NAVIGATION_HISTORY_SNAPSHOT,
  );
  const [publicationSearchState, setPublicationSearchState] =
    useState<ReaderPublicationSearchControllerState>(INITIAL_PUBLICATION_SEARCH_STATE);
  const [seekMapStatus, setSeekMapStatus] = useState<ReaderSeekMapState["status"]>("pending");
  const [recoveryStatus, setRecoveryStatus] = useState<"idle" | "rescanning" | "failed">("idle");
  const [readerSessionController] = useState(() =>
    createReaderSessionController(bookId ?? externalSession?.token ?? null),
  );
  const readerSessionSnapshot = useSyncExternalStore(
    readerSessionController.subscribe,
    readerSessionController.getSnapshot,
    readerSessionController.getSnapshot,
  );
  const readerSessionLifecycle = readerSessionSnapshot.lifecycle;
  const retiring =
    readerSessionLifecycle.phase === "closing" || readerSessionLifecycle.phase === "closed";
  const readerSessionFailure = readerSessionSnapshot.failure;
  const readerSessionIdentity = readerSessionLifecycle.identity;
  useReaderPanelPrewarm(
    readerReady && readerSessionLifecycle.phase === "ready",
    readerSessionIdentity,
  );
  const publicationMode = readerModeForPublication(
    settings.mode,
    readerSessionSnapshot.publicationLayoutCapability,
  );
  const [progressController] = useState(() =>
    book && readerSessionIdentity
      ? createReaderProgressController({
          book,
          identity: readerSessionIdentity,
          onPersistenceFailureChange: setProgressSaveFailed,
          persistence: storage,
          startFromBeginning,
        })
      : null,
  );
  const [{ location, relocatedIdentity }, setRelocatedLocation] = useState<{
    location: ReaderLocation;
    relocatedIdentity: ReaderSessionIdentity | null;
  }>(() => ({
    location: progressController?.getLocation() ?? EMPTY_READER_LOCATION,
    relocatedIdentity: null,
  }));
  const positionReady =
    readerReady && relocatedIdentity !== null && relocatedIdentity === readerSessionIdentity;

  useLayoutEffect(() => {
    appearanceController.activate();
    progressController?.activate();
    readerMainRef.current?.focus({ preventScroll: true });
    return () => {
      appearanceController.teardown();
      void progressController?.teardown();
    };
  }, [appearanceController, progressController]);

  useLayoutEffect(() => {
    presentationController.activate();
    return () => presentationController.teardown();
  }, [presentationController]);

  const activeArchiveId = temporary ? null : archiveSession.archiveId;
  const returnContext = readerReturnContextFromState(routerLocation.state, activeArchiveId);
  const returnDestination = readerReturnNavigation(returnContext);
  const backLabel = standalone ? "Close Reader" : readerReturnAccessibleLabel(returnContext);
  const isBookFileMissing = book?.isFileMissing ?? false;
  const settingsPersistenceFailed = appearance.persistenceFailed;
  const readerSource = useReaderSource({
    active: Boolean(externalSession || (bookId && activeArchiveId && !isBookFileMissing)),
    archiveId: activeArchiveId,
    archiveRootPath,
    bookId: bookId ?? null,
    storage,
    external: externalSource,
  });
  useLayoutEffect(() => {
    if (
      readerSource.status === "ready" &&
      readerSessionIdentity &&
      (readerSessionLifecycle.phase === "acquiring" ||
        readerSessionLifecycle.phase === "recovering")
    ) {
      readerSessionController.sourceAcquired(readerSessionIdentity);
    }
  }, [
    readerSessionController,
    readerSessionIdentity,
    readerSessionLifecycle.phase,
    readerSource.status,
  ]);
  const readerThemeSelection = appearance.readerThemeSelection;
  const chapterSequence = useMemo(
    () => deriveReaderChapterSequence(navigationState.chapters, navigationState.currentChapterId),
    [navigationState.chapters, navigationState.currentChapterId],
  );
  const hasChapterNavigation =
    navigationState.status === "ready" &&
    navigationState.chapters.length > 0 &&
    (chapterSequence.current !== undefined || location.atStart);
  const annotations = useReaderAnnotations({
    activeArchiveId,
    bookId,
    chapterHref: chapterSequence.current?.href,
    chapterLabel: chapterSequence.current?.label,
    location,
    openingError: Boolean(readerSessionFailure),
    readerReady,
    storage,
  });
  const highlights = useReaderHighlights({
    annotations: annotations.annotations,
    bookId,
    mutations: annotations.commands,
  });
  const resolveAnnotationAnchor = useCallback(
    (annotation: Annotation, attemptRecovery: boolean) =>
      viewerRef.current?.resolveAnnotationAnchor(annotation, attemptRecovery) ??
      Promise.resolve<ReaderAnnotationRecoveryResult>({ kind: "failed" }),
    [],
  );
  const navigateToAnnotationLocation = useCallback(
    (cfi: string) => viewerRef.current?.navigateToLocation(cfi) ?? Promise.resolve(false),
    [],
  );
  const {
    handleInvalidHighlightAnchor,
    persistAnchor: persistAnnotationAnchor,
    recoverAnnotationAnchor,
  } = useReaderAnnotationRecovery({
    annotations: annotations.annotations,
    cancelQueuedAnchorUpdate: annotations.cancelQueuedAnchorUpdate,
    commands: annotations.commands,
    queueAnchorUpdate: annotations.queueAnchorUpdate,
    resolveAnchor: resolveAnnotationAnchor,
    session: annotations.session,
  });
  const {
    currentAnnotationId,
    handleLocationChange: handleAnnotationLocationChange,
    navigateToAnnotation,
  } = useReaderAnnotationNavigation({
    annotations: annotations.annotations,
    initialLocation: progressController?.getLocation() ?? EMPTY_READER_LOCATION,
    loadStatus: annotations.loadStatus,
    navigateToLocation: navigateToAnnotationLocation,
    persistAnchor: persistAnnotationAnchor,
    queueAnchorUpdate: annotations.queueAnchorUpdate,
    resolveAnchor: resolveAnnotationAnchor,
    session: annotations.session,
  });
  const { exportCurrentAnnotations } = useReaderAnnotationExport({
    annotations: annotations.annotations,
    book,
    chapters: navigationState.chapters,
  });
  const {
    close: closeNote,
    connectSurface: connectNoteSurface,
    discard: discardNote,
    edit: editNoteDraft,
    editorStateFor: noteEditorStateFor,
    handleEditorUnmount: handleNoteEditorUnmount,
    invalidateOpenRequests,
    open: openAnnotationNote,
    openSelection: openSelectionNote,
    save: saveNote,
    settle: settleNoteEditor,
  } = useReaderNoteSession({
    archiveId: activeArchiveId,
    bookId,
    claimNoteEditing: annotations.claimNoteEditing,
    ensureHighlight: highlights.ensure,
    publishNoteRemoved: annotations.publishNoteRemoved,
    resolveCurrentAnnotation: annotations.resolveCurrentAnnotation,
    retireNoteRemoval: annotations.retireNoteRemoval,
    updateAnnotation: annotations.commands.update,
  });
  const settleReaderLeave = useCallback(async () => {
    if (!(await settleNoteEditor())) return false;
    if (progressController && !(await progressController.flush())) return false;
    if (standalone) await appPreferencesStore.flushPendingWrites();
    return true;
  }, [progressController, settleNoteEditor, standalone]);
  const retireReaderSession = useCallback(async () => {
    invalidateOpenRequests();
    const identity = readerSessionController.getSnapshot().lifecycle.identity;
    if (identity) readerSessionController.close(identity);
    viewerRef.current?.teardown();
    await progressController?.teardown();
  }, [invalidateOpenRequests, progressController, readerSessionController]);
  const controlledTransitions = useReaderControlledTransitions({
    archiveId: activeArchiveId ?? null,
    onTransitionIntent: invalidateOpenRequests,
    readerIdentity: readerSessionIdentity,
    retired: retiring,
    retire: retireReaderSession,
    settle: settleReaderLeave,
  });
  const toolbarVisibility = useReaderToolbarVisibility();
  useLayoutEffect(() => {
    setExitFrame?.({ theme: readerTheme, toolbarExpanded: toolbarVisibility.expanded });
  }, [setExitFrame, readerTheme, toolbarVisibility.expanded]);

  useLayoutEffect(() => {
    const readerPage = readerMainRef.current;
    const toolbar = readerToolbarRef.current;
    if (!readerPage || !toolbar) return;

    let lastHeight = 0;
    const syncToolbarHeight = () => {
      const height = Math.ceil(toolbar.getBoundingClientRect().height);
      if (!Number.isFinite(height) || height <= 0 || height === lastHeight) return;
      lastHeight = height;
      readerPage.style.setProperty("--reader-toolbar-height", `${height}px`);
    };

    syncToolbarHeight();

    if (typeof ResizeObserver !== "undefined") {
      const observer = new ResizeObserver(syncToolbarHeight);
      observer.observe(toolbar);
      return () => observer.disconnect();
    }

    window.addEventListener("resize", syncToolbarHeight);
    return () => window.removeEventListener("resize", syncToolbarHeight);
  }, [readerSessionFailure, readerSessionLifecycle.phase, readerSource.status]);
  const activateToolbarVisibility = toolbarVisibility.activate;
  const deactivateToolbarVisibility = toolbarVisibility.deactivate;
  const sideSurfaces = useReaderSideSurface<ReaderNoteTarget>({
    annotationId: readerNoteTargetAnnotationId,
    onVisibilityOwnershipChange: toolbarVisibility.setSideSurfaceOwned,
    transitions: controlledTransitions,
  });
  const {
    annotationButtonRef,
    annotationsOpen,
    closeAnnotations,
    closeSearch,
    closeSettings,
    closeNavigation,
    closeTopmost,
    dismissalController,
    getNoteTarget,
    noteTarget,
    openSearch,
    restoreAnnotationsFocus,
    restoreFocusAnnotationId: annotationFocusTargetId,
    returnNoteToAnnotations,
    searchButtonRef,
    searchOpen,
    settingsButtonRef,
    settingsOpen,
    showNoteTarget,
    surface: sideSurface,
    navigationButtonRef,
    navigationOpen,
    toggleAnnotations,
    toggleSearch,
    toggleSettings,
    toggleNavigation,
    updateNoteTarget,
  } = sideSurfaces;
  const leaveReader = controlledTransitions.leaveReader;
  const reloadReader = useCallback(() => {
    // A rejected chunk can remain cached for this document. Retire through the normal exit owner.
    void leaveReader(() => window.location.reload());
  }, [leaveReader]);
  const runControlledReaderTransition = controlledTransitions.runControlledTransition;

  const navigateHistoryBack = useCallback(
    () =>
      runControlledReaderTransition(
        () => viewerRef.current?.navigateBack() ?? Promise.resolve(false),
      ),
    [runControlledReaderTransition],
  );
  const navigateHistoryForward = useCallback(
    () =>
      runControlledReaderTransition(
        () => viewerRef.current?.navigateForward() ?? Promise.resolve(false),
      ),
    [runControlledReaderTransition],
  );

  const resolveProgressSeekPreview = useCallback(
    (percentage: number) => viewerRef.current?.resolveSeekPreview(percentage) ?? null,
    [],
  );
  const navigateToProgressPercentage = useCallback(
    (percentage: number) =>
      runControlledReaderTransition(
        () => viewerRef.current?.navigateToSeekPercentage(percentage) ?? Promise.resolve(false),
      ),
    [runControlledReaderTransition],
  );
  const handleSeekMapChange = useCallback(
    (state: ReaderSeekMapState) => setSeekMapStatus(state.status),
    [],
  );

  useLayoutEffect(
    () =>
      connectNoteSurface({
        closeTarget: returnNoteToAnnotations,
        getTarget: getNoteTarget,
        showTarget: showNoteTarget,
        updateTarget: updateNoteTarget,
      }),
    [connectNoteSurface, getNoteTarget, returnNoteToAnnotations, showNoteTarget, updateNoteTarget],
  );
  const nextVolume = useReaderSeriesContinuation({
    book,
    isReaderReady: readerReady && !standalone,
    progressPercent: location.percentage,
    storage,
  });

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const movePrevious = useCallback(() => {
    void viewerRef.current?.previous();
  }, []);

  const moveNext = useCallback(() => {
    void viewerRef.current?.next();
  }, []);

  const navigateToLibraryView = useCallback(
    (view: "favorites" | "folders" | "library" | "series", focusSearch = false) => {
      const params = new URLSearchParams();
      params.set("view", view);
      if (activeArchiveId) {
        params.set("archiveId", activeArchiveId);
      }

      return leaveReader(() =>
        navigate(`/?${params.toString()}`, {
          state: focusSearch ? { quickAction: QUICK_ACTION_SEARCH_BOOKS_REQUEST } : undefined,
        }),
      ).then(() => undefined);
    },
    [activeArchiveId, leaveReader, navigate],
  );

  const closeStandaloneReader = useCallback(async () => {
    if (!externalSession || standaloneClosePending.current) return;
    standaloneClosePending.current = true;
    setStandaloneCloseStatus("closing");
    let settled = false;
    try {
      invalidateOpenRequests();
      // Native window destruction owns renderer cleanup. Do not retire a live Reader
      // before close succeeds: a failed close must leave its content usable.
      settled = await settleReaderLeave();
      if (!settled) {
        setStandaloneCloseStatus("save-failed");
        activateToolbarVisibility();
        return;
      }
      await closeStandaloneReaderWindow(externalSession.token);
      setStandaloneCloseStatus(undefined);
    } catch (error) {
      console.error(settled ? "Unable to close standalone Reader" : "Unable to save Reader", error);
      setStandaloneCloseStatus(settled ? "close-failed" : "save-failed");
      activateToolbarVisibility();
    } finally {
      standaloneClosePending.current = false;
    }
  }, [activateToolbarVisibility, externalSession, invalidateOpenRequests, settleReaderLeave]);
  useEffect(() => {
    if (!standalone || !isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void getCurrentWindow()
      .onCloseRequested((event) => {
        event.preventDefault();
        void closeStandaloneReader();
      })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch((error: unknown) => {
        console.error("Unable to intercept standalone Reader close", error);
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [closeStandaloneReader, standalone]);

  const returnToOrigin = useCallback(() => {
    if (standalone) {
      void closeStandaloneReader();
      return;
    }
    void leaveReader(() =>
      navigate(returnDestination.href, {
        replace: true,
        state: returnDestination.state,
      }),
    );
  }, [closeStandaloneReader, leaveReader, navigate, returnDestination, standalone]);

  const readerSearchInputRef = useRef<HTMLInputElement>(null);
  const searchSurfaceWasOpenRef = useRef(false);
  const focusReaderSearch = useCallback(() => {
    if (searchOpen) {
      readerSearchInputRef.current?.focus({ preventScroll: true });
      return;
    }
    openSearch();
  }, [openSearch, searchOpen]);

  useLayoutEffect(() => {
    if (searchOpen) searchSurfaceWasOpenRef.current = true;
    if (searchSurfaceWasOpenRef.current && sideSurface === null) {
      viewerRef.current?.closePublicationSearch();
      searchSurfaceWasOpenRef.current = false;
    }
  }, [searchOpen, sideSurface]);

  const setReaderSearchQuery = useCallback((query: string) => {
    viewerRef.current?.setPublicationSearchQuery(query);
  }, []);
  const navigateToSearchResult = useCallback(
    (resultId: string) =>
      viewerRef.current?.navigateToPublicationSearchResult(resultId) ?? Promise.resolve(false),
    [],
  );
  const navigateToNextSearchResult = useCallback(
    () => viewerRef.current?.nextPublicationSearchResult() ?? Promise.resolve(false),
    [],
  );
  const navigateToPreviousSearchResult = useCallback(
    () => viewerRef.current?.previousPublicationSearchResult() ?? Promise.resolve(false),
    [],
  );

  const {
    canToggleCurrent: canToggleCurrentBookmark,
    toggleCurrent: toggleCurrentBookmark,
    toggleDisabledReason: bookmarkToggleDisabledReason,
  } = annotations;
  const quickActionCommands = useMemo<QuickActionRegistration[]>(() => {
    const navigationDisabledReason =
      navigationState.status === "loading"
        ? "Book navigation is still loading."
        : navigationState.chapters.length +
              navigationState.landmarks.length +
              navigationState.pageReferences.length ===
            0
          ? "This book has no usable EPUB navigation."
          : undefined;
    const bookmarkAvailability = canToggleCurrentBookmark
      ? { available: true as const }
      : {
          available: false as const,
          reason: bookmarkToggleDisabledReason ?? "The current location cannot be bookmarked.",
        };
    const canHandleReaderCommand = (event: KeyboardEvent) => isReaderKeyboardCommandEligible(event);

    const commands: QuickActionRegistration[] = [
      ...(!standalone
        ? [
            {
              configuration: "unbound",
              execute: () => navigateToLibraryView("library", true),
              group: "Library",
              id: "reader.search-books",
              keywords: ["find books", "search library"],
              label: "Search books",
              order: 40,
              scope: "reader",
            } satisfies QuickActionRegistration,
          ]
        : []),
      {
        ...commandDefinitions.focusSearch,
        allowInReaderSideSurface: true,
        allowInTextEntry: true,
        availability: { available: true },
        canHandleEvent: (event, context) =>
          context.sourceDocument === context.applicationDocument || canHandleReaderCommand(event),
        execute: focusReaderSearch,
        order: 41,
        scope: "reader",
      },
      ...(!standalone
        ? ([
            {
              configuration: "unbound",
              execute: () => navigateToLibraryView("library"),
              group: "Navigate",
              id: "reader.navigate.library",
              keywords: ["go to collection", "home"],
              label: "Go to Library",
              order: 50,
              scope: "reader",
            },
            {
              configuration: "unbound",
              execute: () => navigateToLibraryView("favorites"),
              group: "Navigate",
              id: "reader.navigate.favorites",
              keywords: ["favorite books", "starred"],
              label: "Go to Favorites",
              order: 52,
              scope: "reader",
            },
            {
              configuration: "unbound",
              execute: () => navigateToLibraryView("folders"),
              group: "Navigate",
              id: "reader.navigate.folders",
              keywords: ["browse folders", "organization"],
              label: "Go to Folders",
              order: 53,
              scope: "reader",
            },
            {
              configuration: "unbound",
              execute: () => navigateToLibraryView("series"),
              group: "Navigate",
              id: "reader.navigate.series",
              keywords: ["browse series", "collections"],
              label: "Go to Series",
              order: 54,
              scope: "reader",
            },
          ] satisfies QuickActionRegistration[])
        : []),
      {
        ...commandDefinitions.readerHistoryBack,
        availability: navigationHistory.canGoBack
          ? { available: true }
          : { available: false, reason: "No earlier Reader location" },
        canHandleEvent: canHandleReaderCommand,
        execute: () => void navigateHistoryBack(),
        scope: "reader",
        showInPalette: false,
      },
      {
        ...commandDefinitions.readerHistoryForward,
        availability: navigationHistory.canGoForward
          ? { available: true }
          : { available: false, reason: "No later Reader location" },
        canHandleEvent: canHandleReaderCommand,
        execute: () => void navigateHistoryForward(),
        scope: "reader",
        showInPalette: false,
      },
      {
        ...commandDefinitions.readerToc,
        availability: navigationDisabledReason
          ? { available: false, reason: navigationDisabledReason }
          : { available: true },
        canHandleEvent: canHandleReaderCommand,
        execute: toggleNavigation,
        keywords: ["book navigation", "toc", "chapters", "contents", "landmarks", "pages"],
        order: 80,
        scope: "reader",
      },
      ...(!temporary
        ? ([
            {
              ...commandDefinitions.readerAnnotations,
              canHandleEvent: canHandleReaderCommand,
              execute: toggleAnnotations,
              keywords: ["bookmarks", "highlights", "notes"],
              order: 81,
              scope: "reader",
            },
            {
              ...commandDefinitions.readerBookmark,
              availability: bookmarkAvailability,
              canHandleEvent: canHandleReaderCommand,
              execute: () => void toggleCurrentBookmark(),
              keywords: ["bookmark", "reading location"],
              order: 82,
              scope: "reader",
            },
          ] satisfies QuickActionRegistration[])
        : []),
      {
        ...commandDefinitions.readerSettings,
        canHandleEvent: canHandleReaderCommand,
        execute: toggleSettings,
        keywords: ["reading settings", "appearance", "layout"],
        order: 83,
        scope: "reader",
      },
      {
        ...commandDefinitions.closeTopmostSurface,
        canHandleEvent: (event, context) =>
          context.sourceDocument === context.applicationDocument ||
          isReaderKeyboardCommandEligible(event),
        execute: () => {
          if (!closeTopmost()) returnToOrigin();
        },
        scope: sideSurface ? "transient-surface" : "reader",
        showInPalette: false,
      },
    ];

    const pagedReaderCommands: QuickActionRegistration[] =
      publicationMode === "continuous"
        ? []
        : [
            {
              ...commandDefinitions.readerPreviousPage,
              canHandleEvent: canHandleReaderCommand,
              execute: movePrevious,
              scope: "reader",
              showInPalette: false,
            },
            {
              ...commandDefinitions.readerPreviousPageKey,
              canHandleEvent: canHandleReaderCommand,
              execute: movePrevious,
              scope: "reader",
              showInPalette: false,
            },
            {
              ...commandDefinitions.readerPreviousPageSpace,
              canHandleEvent: canHandleReaderCommand,
              execute: movePrevious,
              scope: "reader",
              showInPalette: false,
            },
            {
              ...commandDefinitions.readerNextPage,
              canHandleEvent: canHandleReaderCommand,
              execute: moveNext,
              scope: "reader",
              showInPalette: false,
            },
            {
              ...commandDefinitions.readerNextPageKey,
              canHandleEvent: canHandleReaderCommand,
              execute: moveNext,
              scope: "reader",
              showInPalette: false,
            },
            {
              ...commandDefinitions.readerNextPageSpace,
              canHandleEvent: canHandleReaderCommand,
              execute: moveNext,
              scope: "reader",
              showInPalette: false,
            },
          ];

    return [...commands, ...pagedReaderCommands];
  }, [
    bookmarkToggleDisabledReason,
    canToggleCurrentBookmark,
    closeTopmost,
    focusReaderSearch,
    moveNext,
    movePrevious,
    navigateHistoryBack,
    navigateHistoryForward,
    navigateToLibraryView,
    navigationHistory.canGoBack,
    navigationHistory.canGoForward,
    navigationState.chapters.length,
    navigationState.landmarks.length,
    navigationState.pageReferences.length,
    navigationState.status,
    returnToOrigin,
    publicationMode,
    sideSurface,
    standalone,
    toggleAnnotations,
    toggleCurrentBookmark,
    toggleSettings,
    toggleNavigation,
    temporary,
  ]);
  useRegisterQuickActions(
    "reader",
    retiring || standaloneCloseStatus === "closing" ? [] : quickActionCommands,
  );

  const navigateToNavigationItem = useCallback(
    (itemId: string) =>
      runControlledReaderTransition(
        () => viewerRef.current?.navigateToNavigationItem(itemId) ?? Promise.resolve(false),
      ),
    [runControlledReaderTransition],
  );
  const navigateToChapter = navigateToNavigationItem;

  const removeAnnotation = useCallback(
    (annotation: Annotation) => annotations.remove(annotation),
    [annotations],
  );

  const removeHighlight = useCallback(
    (annotationId: string) => {
      const annotation = highlights.highlights.find((candidate) => candidate.id === annotationId);
      return annotation ? annotations.remove(annotation) : Promise.resolve(false);
    },
    [annotations, highlights.highlights],
  );

  const movePreviousChapter = useCallback(() => {
    if (chapterSequence.previousChapterId) {
      void navigateToChapter(chapterSequence.previousChapterId);
    }
  }, [chapterSequence.previousChapterId, navigateToChapter]);

  const moveNextChapter = useCallback(() => {
    if (chapterSequence.nextChapterId) {
      void navigateToChapter(chapterSequence.nextChapterId);
    }
  }, [chapterSequence.nextChapterId, navigateToChapter]);

  const openNextVolume = useCallback(() => {
    if (!nextVolume) return;
    void leaveReader(() =>
      navigate(canonicalReaderRoute(nextVolume.id), {
        replace: true,
        state: returnContext ? { readerReturnContext: returnContext } : undefined,
      }),
    );
  }, [leaveReader, navigate, nextVolume, returnContext]);

  const changeSettings = useCallback(
    (nextSettings: ReaderSettings) => {
      void appearanceController.commitSettings(nextSettings);
    },
    [appearanceController],
  );

  const changeReaderTheme = useCallback(
    (readerTheme: Parameters<typeof appearanceController.commitReaderTheme>[0]) => {
      void appearanceController.commitReaderTheme(readerTheme);
    },
    [appearanceController],
  );
  const openDictionarySettings = useCallback(() => openSettings(), [openSettings]);

  const handleReady = useCallback(
    (identity: Parameters<typeof readerSessionController.ready>[0]) => {
      if (isBookFileMissing || !readerSessionController.ready(identity)) return;
      setReaderReady(true);
      activateToolbarVisibility();
      progressController?.recordOpened(identity);
    },
    [activateToolbarVisibility, isBookFileMissing, progressController, readerSessionController],
  );

  const handleLocationChange = useCallback(
    (relocation: ReaderRelocation) => {
      if (!readerSessionIdentity || standaloneClosePending.current) return;
      const nextLocation = progressController
        ? progressController.acceptRelocation(readerSessionIdentity, relocation)
        : normalizeReaderLocation(relocation);
      if (!nextLocation) return;

      setRelocatedLocation({ location: nextLocation, relocatedIdentity: readerSessionIdentity });
      handleAnnotationLocationChange(nextLocation);
    },
    [handleAnnotationLocationChange, progressController, readerSessionIdentity],
  );

  const handleViewerError = useCallback(
    (identity: Parameters<typeof readerSessionController.fail>[0], error: EpubSessionError) => {
      const failureKind = error.kind === "open-failed" ? "epub-open-failed" : null;
      if (!failureKind || !readerSessionController.fail(identity, failureKind)) return;
      setReaderReady(false);
      deactivateToolbarVisibility();
      setNavigationState(createLoadingReaderNavigationState());
    },
    [deactivateToolbarVisibility, readerSessionController],
  );

  const handleSessionRetry = useCallback(() => {
    const failedIdentity = readerSessionController.getSnapshot().failure?.identity;
    if (!failedIdentity) return;
    const recoveryIdentity = readerSessionController.retry(
      failedIdentity,
      () => viewerRef.current?.teardown(),
      (replacementIdentity) =>
        progressController?.replaceIdentity(failedIdentity, replacementIdentity) ?? true,
    );
    if (!recoveryIdentity) return;
    setReaderReady(false);
    deactivateToolbarVisibility();
    setNavigationState(createLoadingReaderNavigationState());
  }, [deactivateToolbarVisibility, progressController, readerSessionController]);

  const handleRescanAndReturn = useCallback(() => {
    setRecoveryStatus("rescanning");
    void storage
      .rescan()
      .then(() => {
        if (!mountedRef.current) return;
        setRecoveryStatus("idle");
        returnToOrigin();
      })
      .catch(() => {
        if (mountedRef.current) {
          setRecoveryStatus("failed");
        }
      });
  }, [returnToOrigin, storage]);

  const handleContentKeyDown = useCallback(
    (event: KeyboardEvent) => {
      if (standaloneClosePending.current || isReaderShortcutTargetBlocked(event.target)) return;
      const sourceDocument =
        (event.target as { ownerDocument?: Document } | null)?.ownerDocument ??
        event.view?.document ??
        document;
      handleKeyboardEvent(event, { applicationDocument: document, sourceDocument });
    },
    [handleKeyboardEvent],
  );

  const recoveryButtonClass = `${readerSurfaceButtonClass} control-hover:border-reader-muted control-hover:bg-reader-surface-hover control-active:control-hover:border-reader-muted control-active:control-hover:bg-reader-surface-hover`;
  const returnLink = (
    <UiButton
      className="inline-flex items-center gap-control-gap rounded-none border-0 bg-transparent p-0 text-body font-medium text-reader-focus no-underline"
      onClick={returnToOrigin}
      size={null}
      type="button"
      variant={null}
    >
      {standalone ? "Close" : "Back"}
    </UiButton>
  );
  let sourceError;
  if (!temporary && (!book || book.isFileMissing)) {
    sourceError = (
      <StatusPage as="section" className="size-full" palette="reader" role="alert">
        <BookOpenText aria-hidden="true" className="size-reader-error-icon" strokeWidth={1.5} />
        <h1>Book file missing</h1>
        <p>This EPUB is no longer in the archive folder.</p>
        <div className={statusActionsClass}>
          {!standalone ? (
            <Button
              className={recoveryButtonClass}
              busy={recoveryStatus === "rescanning"}
              disabled={recoveryStatus === "rescanning"}
              onClick={handleRescanAndReturn}
              size="standard"
              variant="secondary"
            >
              Rescan Library
            </Button>
          ) : null}
          {returnLink}
        </div>
        {!temporary && recoveryStatus === "failed" ? (
          <Alert className="mt-empty-text max-w-status-copy text-body-large" data-tone="error">
            The archive could not be scanned. Try again or return to the Library.
          </Alert>
        ) : null}
      </StatusPage>
    );
  }

  const title = book ? bookTitle(book) : (externalSession?.fileName ?? "Book file missing");
  const fileLease = readerSource.status === "ready" ? readerSource.lease : undefined;
  const isFileLoading = readerSource.status === "loading";
  const isSessionAwaitingSourcePublication =
    Boolean(fileLease) &&
    (readerSessionLifecycle.phase === "acquiring" || readerSessionLifecycle.phase === "recovering");

  if (
    !sourceError &&
    !readerSessionFailure &&
    !isFileLoading &&
    !isSessionAwaitingSourcePublication &&
    (readerSource.status === "error" || !fileLease)
  ) {
    sourceError = (
      <StatusPage as="section" className="size-full" palette="reader" role="alert">
        <BookOpenText aria-hidden="true" className="size-reader-error-icon" strokeWidth={1.5} />
        <h1>EPUB could not be opened</h1>
        <p>
          {readerSource.status === "error"
            ? readerSource.error
            : temporary
              ? "The selected EPUB could not be read."
              : "The EPUB file could not be read. It may have been moved or deleted. Rescan the Library to update it."}
        </p>
        <div className={statusActionsClass}>
          {readerSource.status === "error" && readerSource.retryable ? (
            <Button
              className={recoveryButtonClass}
              onClick={readerSource.retry}
              size="standard"
              variant="secondary"
            >
              Try again
            </Button>
          ) : null}
          {!standalone ? (
            <Button
              className={recoveryButtonClass}
              busy={recoveryStatus === "rescanning"}
              disabled={recoveryStatus === "rescanning"}
              onClick={handleRescanAndReturn}
              size="standard"
              variant="secondary"
            >
              Rescan Library
            </Button>
          ) : null}
          {returnLink}
        </div>
        {!temporary && recoveryStatus === "failed" ? (
          <Alert className="mt-empty-text max-w-status-copy text-body-large" data-tone="error">
            The archive could not be scanned. Try again or return to the Library.
          </Alert>
        ) : null}
      </StatusPage>
    );
  }

  const opening = !sourceError && !readerSessionFailure && !readerReady && !retiring;

  if (retiring) {
    return (
      <main
        className={readerPageClass}
        data-reader-theme={readerTheme.base}
        data-reader-phase={readerSessionLifecycle.phase}
        data-reader-retiring
        data-toolbar-expanded={toolbarVisibility.expanded || undefined}
        id={MAIN_CONTENT_ID}
        ref={readerMainRef}
        style={readerThemeStyle}
        tabIndex={-1}
      >
        <ReaderExitPresentation
          standalone={standalone}
          toolbarExpanded={toolbarVisibility.expanded}
          failure={controlledTransitions.exitFailure}
          onReturn={returnToOrigin}
        />
      </main>
    );
  }

  return (
    <main
      className={readerPageClass}
      data-reader-theme={readerTheme.base}
      data-toolbar-expanded={toolbarVisibility.expanded || undefined}
      data-reader-phase={readerSessionLifecycle.phase}
      aria-busy={standaloneCloseStatus === "closing" || undefined}
      inert={standaloneCloseStatus === "closing"}
      id={MAIN_CONTENT_ID}
      ref={readerMainRef}
      style={readerThemeStyle}
      tabIndex={-1}
    >
      <ReaderSideSurfaceDismissContext.Provider value={dismissalController}>
        <div
          className="pointer-events-none invisible absolute inset-x-0 top-0 z-5 text-reader-text data-visible:pointer-events-auto data-visible:visible"
          data-reader-controls
          aria-hidden={!toolbarVisibility.expanded || undefined}
          data-visible={toolbarVisibility.expanded || undefined}
          inert={!toolbarVisibility.expanded}
        >
          <ReaderToolbar
            temporary={temporary}
            standalone={standalone}
            closeStatus={standaloneCloseStatus}
            backLabel={backLabel}
            chapterProgress={navigationState.chapterProgress}
            chapterTitle={chapterSequence.current?.label}
            hasChapterNavigation={hasChapterNavigation}
            historyBackAriaKeyShortcuts={ariaKeyShortcut(
              commandDefinitions.readerHistoryBack.defaultBinding,
            )}
            historyBackDisabled={!navigationHistory.canGoBack}
            historyForwardAriaKeyShortcuts={ariaKeyShortcut(
              commandDefinitions.readerHistoryForward.defaultBinding,
            )}
            historyForwardDisabled={!navigationHistory.canGoForward}
            bookmarkActive={Boolean(annotations.currentBookmark)}
            bookmarkBusy={annotations.busy}
            bookmarkToggleDisabled={!annotations.canToggleCurrent}
            bookmarkToggleDisabledReason={annotations.toggleDisabledReason}
            annotationsOpen={annotationsOpen}
            onBack={returnToOrigin}
            onHistoryBack={() => void navigateHistoryBack()}
            onHistoryForward={() => void navigateHistoryForward()}
            onAnnotations={toggleAnnotations}
            onToggleBookmark={() => void annotations.toggleCurrent()}
            onNextChapter={moveNextChapter}
            onPreviousChapter={movePreviousChapter}
            onSearch={toggleSearch}
            onSettings={toggleSettings}
            onNavigation={toggleNavigation}
            percentage={positionReady ? location.percentage : undefined}
            progressSaveFailed={progressSaveFailed}
            nextChapterDisabled={!chapterSequence.nextChapterId}
            previousChapterDisabled={!chapterSequence.previousChapterId}
            title={title}
            toolbarRef={readerToolbarRef}
            searchAriaKeyShortcuts={focusSearchAriaKeyShortcuts}
            searchButtonRef={searchButtonRef}
            searchOpen={searchOpen}
            settingsOpen={settingsOpen}
            annotationsAriaKeyShortcuts={ariaKeyShortcut(
              getCommandBinding(commandDefinitions.readerAnnotations.id),
            )}
            bookmarkAriaKeyShortcuts={ariaKeyShortcut(
              getCommandBinding(commandDefinitions.readerBookmark.id),
            )}
            settingsAriaKeyShortcuts={ariaKeyShortcut(
              getCommandBinding(commandDefinitions.readerSettings.id),
            )}
            navigationAriaKeyShortcuts={ariaKeyShortcut(
              getCommandBinding(commandDefinitions.readerToc.id),
            )}
            settingsButtonRef={settingsButtonRef}
            navigationButtonRef={navigationButtonRef}
            navigationOpen={navigationOpen}
            annotationButtonRef={annotationButtonRef}
          />
        </div>
        <ReaderToolbarVisibilityToggle
          expanded={toolbarVisibility.expanded}
          onToggle={toolbarVisibility.toggle}
        />
        {positionReady ? (
          <ReaderProgressBar
            onSeek={navigateToProgressPercentage}
            percentage={location.percentage}
            placement={settings.progressPlacement}
            resolveSeekPreview={resolveProgressSeekPreview}
            seekable={seekMapStatus === "ready"}
          />
        ) : null}

        <div className={readerStageClass} data-reader-stage aria-busy={opening || undefined}>
          {sourceError ??
            (readerSessionFailure ? (
              <StatusPage as="section" className="size-full" palette="reader" role="alert">
                <BookOpenText
                  aria-hidden="true"
                  className="size-reader-error-icon"
                  strokeWidth={1.5}
                />
                <h1>EPUB could not be opened</h1>
                <p>{readerSessionFailure.message}</p>
                <div className={statusActionsClass}>
                  <Button
                    className={recoveryButtonClass}
                    onClick={handleSessionRetry}
                    size="standard"
                    variant="secondary"
                  >
                    Try again
                  </Button>
                  {returnLink}
                </div>
              </StatusPage>
            ) : fileLease &&
              readerSessionIdentity &&
              (readerSessionLifecycle.phase === "starting" ||
                readerSessionLifecycle.phase === "ready") ? (
              <EpubViewer
                externalOpeningStatus
                contentTheme={appearance.contentTheme}
                presentation={bookPresentation.presentation}
                ref={viewerRef}
                fileLease={fileLease}
                highlights={highlights.highlights}
                initialCfi={progressController?.getInitialCfi()}
                interactionBlocked={sideSurface !== null}
                onError={handleViewerError}
                allowAnnotations={!temporary}
                onHighlightAnchorInvalid={temporary ? undefined : handleInvalidHighlightAnchor}
                onHighlightInteractionClear={
                  temporary ? undefined : highlights.clearInteractionFeedback
                }
                onHighlightInteractionError={
                  temporary ? undefined : highlights.reportInteractionFeedback
                }
                onKeyDown={handleContentKeyDown}
                onLocationChange={handleLocationChange}
                onManageDictionaries={openDictionarySettings}
                onOpenNote={temporary ? undefined : openSelectionNote}
                onCreateHighlight={temporary ? undefined : highlights.create}
                onRecolorHighlight={temporary ? undefined : highlights.recolor}
                onRemoveHighlight={temporary ? undefined : removeHighlight}
                onNavigationChange={setNavigationState}
                onNavigationHistoryChange={setNavigationHistory}
                onPublicationSearchChange={setPublicationSearchState}
                onPublicationLayoutCapability={
                  readerSessionController.setPublicationLayoutCapability
                }
                onSeekMapChange={handleSeekMapChange}
                onReady={handleReady}
                publicationLayoutCapability={readerSessionSnapshot.publicationLayoutCapability}
                readerTheme={readerTheme}
                sessionIdentity={readerSessionIdentity}
                settings={settings}
              />
            ) : null)}
          {opening ? <ReaderOpeningStatus /> : null}
        </div>

        {annotations.feedback ? (
          <div
            aria-atomic="true"
            className="absolute end-reader-inset bottom-reader-inset z-9 flex max-w-reader-annotation-feedback items-center gap-reader-compact-gap rounded-menu border-standard border-solid border-reader-line bg-reader-surface px-reader-panel-edge py-reader-compact-gap text-meta-only text-reader-text shadow-app-popover"
            data-reader-annotation-feedback=""
            data-tone={annotations.feedback.kind === "error" ? "error" : undefined}
            role={annotations.feedback.kind === "error" ? "alert" : "status"}
          >
            <span className="min-w-0 flex-1">{annotations.feedback.message}</span>
            {annotations.feedback.kind === "removed" ? (
              <UiButton
                className="rounded-none border-0 bg-transparent p-0 font-semibold text-reader-focus"
                onClick={() => void annotations.undoRemove()}
                size={null}
                type="button"
                variant={null}
              >
                Undo
              </UiButton>
            ) : null}
            <IconButton
              className="border-0 font-semibold text-reader-muted control-hover:bg-transparent control-hover:text-reader-muted control-active:bg-transparent control-active:text-reader-muted focus-visible:text-reader-strong control-hover:focus-visible:text-reader-strong control-active:focus-visible:text-reader-strong"
              label="Dismiss annotation message"
              onClick={annotations.clearFeedback}
              size="compact"
            >
              <X aria-hidden="true" />
            </IconButton>
          </div>
        ) : null}

        {highlights.feedback ? (
          <div
            className="absolute end-reader-inset bottom-reader-inset z-9 flex min-h-control-prominent max-w-reader-highlight-feedback items-center gap-reader-compact-gap rounded-control border-standard border-solid border-error-border bg-reader-surface py-control-gap-compact pr-menu-item-block pl-reader-panel-edge text-meta-only text-error shadow-app-popover"
            data-reader-highlight-feedback=""
            data-tone={highlights.feedback.kind === "persistence" ? "error" : undefined}
            role="alert"
          >
            <span>{highlights.feedback.message}</span>
            <IconButton
              label="Dismiss highlight message"
              onClick={highlights.clearFeedback}
              size="compact"
            >
              <X aria-hidden="true" />
            </IconButton>
          </div>
        ) : null}

        {!standalone && !readerSessionFailure && nextVolume ? (
          <ReaderNextVolumePrompt book={nextVolume} onOpen={openNextVolume} />
        ) : null}

        <ReaderSideDrawer
          key={activeArchiveId ?? externalSession?.token}
          open={sideSurface !== null}
          onDismiss={closeTopmost}
        >
          {sideSurface ? (
            <>
              {!temporary && annotationsOpen ? (
                <>
                  <LazyReaderAnnotationsPanel
                    onModuleReload={reloadReader}
                    active={!noteTarget}
                    annotations={annotations.annotations}
                    currentAnnotationId={currentAnnotationId}
                    currentCfi={location.cfi}
                    loadStatus={annotations.loadStatus}
                    navigation={navigationState}
                    onClose={closeAnnotations}
                    onEditNote={openAnnotationNote}
                    onExport={exportCurrentAnnotations}
                    onNavigate={navigateToAnnotation}
                    onRecover={recoverAnnotationAnchor}
                    onRecolorHighlight={highlights.recolor}
                    onReload={annotations.reload}
                    onRemove={removeAnnotation}
                    onUpdateBookmarkLabel={annotations.updateLabel}
                    restoreFocusAnnotationId={annotationFocusTargetId}
                    restoreFocusOnOpen={restoreAnnotationsFocus}
                  />
                  {noteTarget && noteEditorStateFor(noteTarget) ? (
                    <ReaderNoteEditor
                      keepsHighlightOnEmptyClose={noteTarget.keepsHighlightOnEmptyClose}
                      key={noteTarget.editorKey}
                      onBack={(restoreFocus) => void closeNote(noteTarget, restoreFocus)}
                      onDelete={() => void discardNote(noteTarget)}
                      onDraftChange={(note) => editNoteDraft(noteTarget, note)}
                      onRetry={() => void saveNote(noteTarget)}
                      onUnmount={() => handleNoteEditorUnmount(noteTarget)}
                      state={noteEditorStateFor(noteTarget)!}
                    />
                  ) : null}
                </>
              ) : null}

              {searchOpen ? (
                <LazyReaderSearchPanel
                  onModuleReload={reloadReader}
                  inputRef={readerSearchInputRef}
                  onActivateResult={navigateToSearchResult}
                  onClose={closeSearch}
                  onNextResult={navigateToNextSearchResult}
                  onPreviousResult={navigateToPreviousSearchResult}
                  onQueryChange={setReaderSearchQuery}
                  state={publicationSearchState}
                />
              ) : null}

              {navigationOpen ? (
                <LazyReaderNavigationPanel
                  onModuleReload={reloadReader}
                  navigation={navigationState}
                  onClose={closeNavigation}
                  onNavigate={navigateToNavigationItem}
                />
              ) : null}

              {settingsOpen ? (
                <ReaderSettingsPanel
                  presentation={bookPresentation.presentation}
                  presentationStatus={bookPresentation.status}
                  onPresentationCommit={(selection) =>
                    void presentationController.commit(selection)
                  }
                  onPresentationRetry={() => void presentationController.retry()}
                  layoutCapability={readerSessionSnapshot.publicationLayoutCapability}
                  onClose={closeSettings}
                  onReaderThemeCommit={changeReaderTheme}
                  onReaderThemeOpen={() => void themeCatalog.refresh()}
                  onSettingsCommit={changeSettings}
                  persistenceFailed={settingsPersistenceFailed}
                  readerThemeCatalogError={themeCatalog.error}
                  readerThemeEntries={themeCatalog.entries}
                  readerThemeSelection={readerThemeSelection}
                  settings={settings}
                />
              ) : null}
            </>
          ) : null}
        </ReaderSideDrawer>
      </ReaderSideSurfaceDismissContext.Provider>
    </main>
  );
}
