import { LoadingStatus } from "../components/LoadingStatus";
import { statusActionsClass } from "../components/statusStyles";
import { StatusPage } from "../components/StatusPage";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { RouterProvider } from "react-router-dom";

import { AppErrorBoundary } from "../components/AppErrorBoundary";
import { Button } from "../components/Button";
import { ARCHIVE_MANAGER_MAIN_CONTENT_ID, MAIN_CONTENT_ID } from "../components/SkipLink";
import { TooltipProvider } from "../components/Tooltip";
import { WindowTitlebar } from "../components/WindowTitlebar";
import { ArchiveGate } from "../features/archive/ArchiveGate";
import { ArchiveManagerWindowLoading } from "../features/archive/ArchiveManagerWindowLoading";
import {
  hideMainWindowForStartup,
  listenForArchiveManagerClosed,
  quitFromStartup,
} from "../features/archive/archiveManagerLifecycle";
import { LibraryStorageProvider } from "../storage/LibraryStorageContext";
import { QuickActionsProvider } from "../features/quick-actions/QuickActionsProvider";
import { getLibraryStorage } from "../storage/defaultLibraryStorage";
import { archiveStore } from "../stores/archiveStore";
import { startNavigationStateTracking } from "./navigationState";
import { router } from "./router";
import { ReaderExitFrameContext, type ReaderExitFrame } from "./readerExitFrame";
import {
  initializeMainStartup,
  resumeInitialStartupAfterArchiveManagerClose,
  restoreRememberedReaderRoute,
  StartupArchiveManagerOpenError,
} from "./startupController";
import { MainWindowStateController } from "./windowState";
import { resolveWindowMode } from "./windowMode";
import { appearanceRuntime } from "../themes/appearanceRuntimeInstance";
import { startupTrace } from "./startupTrace";
import { focusPresentationRuntime } from "./inputModality";
import { AppUpdateRuntime } from "../features/updates/AppUpdateRuntime";
import { AppearanceStatus } from "./AppearanceStatus";
import { UtilityWindowContentBoundary, UtilityWindowFrame } from "./UtilityWindowFrame";
import { WindowFrame } from "./WindowFrame";
import { useManagedWindowShellReady } from "./useManagedWindowShellReady";
import { installBrowserContextMenuPolicy } from "./browserContextMenuPolicy";
import { loadColdStartEpub, type ExternalReaderRequest } from "./coldStartEpubClient";
import { StandaloneReaderStartup } from "./StandaloneReaderStartup";

const ArchiveManagerWindow = lazy(() =>
  import("../features/archive/ArchiveManagerWindow").then((module) => ({
    default: module.ArchiveManagerWindow,
  })),
);
const AboutWindow = lazy(() =>
  import("../features/about/AboutWindow").then((module) => ({
    default: module.AboutWindow,
  })),
);
const SettingsWindow = lazy(() =>
  import("../features/settings/StandaloneSettingsWindow").then((module) => ({
    default: module.SettingsWindow,
  })),
);
const ThemeManagerWindow = lazy(() =>
  import("../features/themes/ThemeManagerWindow").then((module) => ({
    default: module.ThemeManagerWindow,
  })),
);

function subscribeToRouteChanges(listener: () => void): () => void {
  return router.subscribe(listener);
}

export function App() {
  const mode = resolveWindowMode();
  const needsLaunchRequest = mode === "main" || mode === "standalone-reader";
  const [launch, setLaunch] = useState<
    | { status: "checking" }
    | { status: "ready"; request: ExternalReaderRequest | null }
    | { status: "error" }
  >({ status: "checking" });

  useEffect(() => {
    if (!needsLaunchRequest) return;
    let active = true;
    void loadColdStartEpub().then(
      (request) => {
        if (active) setLaunch({ status: "ready", request });
      },
      (error: unknown) => {
        console.error("Unable to inspect the cold-start EPUB request", error);
        if (active) setLaunch({ status: "error" });
      },
    );
    return () => {
      active = false;
    };
  }, [needsLaunchRequest]);

  useLayoutEffect(() => installBrowserContextMenuPolicy(document), []);

  const { ready } = useSyncExternalStore(
    appearanceRuntime.subscribe,
    appearanceRuntime.getStartupSnapshot,
    appearanceRuntime.getStartupSnapshot,
  );
  useEffect(() => {
    const stop = appearanceRuntime.start();
    startupTrace.mark("appearance-runtime");
    return stop;
  }, []);

  return (
    <>
      <AppearanceStatus />
      {ready && !needsLaunchRequest && <AppWindow externalReaderRequest={null} />}
      {ready && needsLaunchRequest && launch.status === "checking" && <StartupLoading />}
      {ready && needsLaunchRequest && launch.status === "ready" && (
        <AppWindow externalReaderRequest={launch.request} />
      )}
      {ready && needsLaunchRequest && launch.status === "error" && (
        <StandaloneReaderStartup request={null} />
      )}
    </>
  );
}

function AppWindow({
  externalReaderRequest,
}: {
  externalReaderRequest: ExternalReaderRequest | null;
}) {
  const windowMode = resolveWindowMode({ coldStartEpub: externalReaderRequest?.token });
  useManagedWindowShellReady(windowMode);

  useEffect(() => focusPresentationRuntime.start(document), []);

  if (windowMode === "standalone-reader") {
    return <StandaloneReaderStartup request={externalReaderRequest} />;
  }

  if (windowMode === "archive-manager") {
    return (
      <TooltipProvider subscribeToRouteChanges={subscribeToRouteChanges}>
        <WindowFrame
          mode="archive-manager"
          skipTarget={ARCHIVE_MANAGER_MAIN_CONTENT_ID}
          titlebar={<WindowTitlebar canMaximize={false} utility />}
        >
          <UtilityWindowContentBoundary fallback={<ArchiveManagerWindowLoading failed />}>
            <Suspense fallback={<ArchiveManagerWindowLoading />}>
              <ArchiveManagerWindow />
            </Suspense>
          </UtilityWindowContentBoundary>
        </WindowFrame>
      </TooltipProvider>
    );
  }

  if (windowMode === "about") {
    return (
      <TooltipProvider>
        <UtilityWindowFrame mode="about">
          <AboutWindow />
        </UtilityWindowFrame>
      </TooltipProvider>
    );
  }

  if (windowMode === "settings") {
    return (
      <TooltipProvider>
        <UtilityWindowFrame mode="settings">
          <SettingsWindow />
        </UtilityWindowFrame>
      </TooltipProvider>
    );
  }

  if (windowMode === "theme-manager") {
    return (
      <TooltipProvider>
        <UtilityWindowFrame mode="theme-manager">
          <ThemeManagerWindow />
        </UtilityWindowFrame>
      </TooltipProvider>
    );
  }

  return (
    <TooltipProvider subscribeToRouteChanges={subscribeToRouteChanges}>
      <MainWindowApp />
    </TooltipProvider>
  );
}

type MainWindowStartupState =
  | { status: "loading" }
  | { status: "manager" }
  | {
      preparedArchive: NonNullable<
        Awaited<ReturnType<typeof initializeMainStartup>>["preparedArchive"]
      >;
      status: "app";
    }
  | { message: string; status: "error" };

type InitialStartupPhase =
  "initializing" | "archive-manager-open" | "completing-archive-manager" | "mounted" | "failed";

type InitialStartupAttempt = {
  archiveManagerCloseReceived: boolean;
  completion: Promise<void> | null;
  id: number;
  phase: InitialStartupPhase;
};

function StartupLoading() {
  return (
    <WindowFrame mode="startup" skipTarget={MAIN_CONTENT_ID}>
      <StartupLoadingContent />
    </WindowFrame>
  );
}

function StartupLoadingContent() {
  return (
    <main
      className="archive-setup appearance-startup-shell fixed inset-0 z-30 grid place-items-center bg-canvas-deep"
      data-startup-loading
      id={MAIN_CONTENT_ID}
      tabIndex={-1}
    >
      <LoadingStatus message="Opening Archeion" className="font-startup text-text" showMessage />
    </main>
  );
}

function MainWindowApp() {
  const [readerExitFrame, setReaderExitFrame] = useState<ReaderExitFrame | null>(null);
  const [startupState, setStartupState] = useState<MainWindowStartupState>({ status: "loading" });
  const startupAttemptRef = useRef<InitialStartupAttempt | null>(null);
  const startupAttemptSequenceRef = useRef(0);

  const publishStartupError = useCallback((attempt: InitialStartupAttempt, message: string) => {
    if (startupAttemptRef.current !== attempt) return;

    attempt.phase = "failed";
    setStartupState({ message, status: "error" });
  }, []);

  const completeInitialStartup = useCallback(
    (attempt: InitialStartupAttempt): Promise<void> => {
      if (startupAttemptRef.current !== attempt) {
        return attempt.completion ?? Promise.resolve();
      }

      if (
        attempt.phase === "completing-archive-manager" ||
        attempt.phase === "mounted" ||
        attempt.phase === "failed"
      ) {
        return attempt.completion ?? Promise.resolve();
      }

      if (!attempt.archiveManagerCloseReceived || attempt.phase !== "archive-manager-open") {
        return Promise.resolve();
      }

      attempt.phase = "completing-archive-manager";
      const completion = (async () => {
        try {
          const preparedArchive = await resumeInitialStartupAfterArchiveManagerClose({
            getArchiveState: archiveStore.getSnapshot,
            getStorage: getLibraryStorage,
            isCurrentAttempt: () =>
              startupAttemptRef.current === attempt &&
              attempt.phase === "completing-archive-manager",
            navigateToLibrary: () => router.navigate("/", { replace: true }),
            refreshActiveArchive: () => archiveStore.refreshActiveArchive(),
          });

          if (startupAttemptRef.current !== attempt) return;

          if (!preparedArchive) {
            publishStartupError(attempt, "Archeion could not open the selected archive.");
            return;
          }

          attempt.phase = "mounted";
          setStartupState({ preparedArchive, status: "app" });
        } catch (error) {
          console.error("Archive Manager startup completion failed", error);
          publishStartupError(attempt, "Archeion could not open the selected archive.");
        }
      })();

      attempt.completion = completion;
      return completion;
    },
    [publishStartupError],
  );

  const runStartup = useCallback(async () => {
    const attempt: InitialStartupAttempt = {
      archiveManagerCloseReceived: false,
      completion: null,
      id: startupAttemptSequenceRef.current + 1,
      phase: "initializing",
    };
    startupAttemptSequenceRef.current = attempt.id;
    startupAttemptRef.current = attempt;
    setStartupState({ status: "loading" });

    try {
      const result = await initializeMainStartup({
        onArchiveManagerOpened: () => {
          if (startupAttemptRef.current !== attempt || attempt.phase !== "initializing") return;

          attempt.phase = "archive-manager-open";
          if (attempt.archiveManagerCloseReceived) {
            void completeInitialStartup(attempt);
          }
        },
        restoreReaderRoute: (preferences, storage) =>
          restoreRememberedReaderRoute(preferences, storage, {
            getCurrentPathname: () => router.state.location.pathname,
            navigate: (path) => router.navigate(path, { replace: true }),
          }),
      });

      if (startupAttemptRef.current !== attempt) return;
      if (
        attempt.phase === "completing-archive-manager" ||
        attempt.phase === "mounted" ||
        attempt.phase === "failed"
      ) {
        return;
      }

      if (result.showArchiveManager) {
        attempt.phase = "archive-manager-open";
        if (attempt.archiveManagerCloseReceived) {
          void completeInitialStartup(attempt);
          return;
        }

        setStartupState({ status: "manager" });
        return;
      }

      attempt.phase = "mounted";
      setStartupState({ preparedArchive: result.preparedArchive, status: "app" });
    } catch (error) {
      console.error("Archeion startup failed", error);
      if (
        startupAttemptRef.current !== attempt ||
        attempt.phase === "completing-archive-manager" ||
        attempt.phase === "mounted" ||
        attempt.phase === "failed"
      ) {
        return;
      }

      publishStartupError(
        attempt,
        error instanceof StartupArchiveManagerOpenError
          ? error.message
          : "Archeion could not finish startup.",
      );
    }
  }, [completeInitialStartup, publishStartupError]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: () => void = () => undefined;

    void listenForArchiveManagerClosed(() => {
      const attempt = startupAttemptRef.current;
      if (!attempt || attempt.phase === "mounted" || attempt.phase === "failed" || cancelled) {
        return;
      }

      attempt.archiveManagerCloseReceived = true;
      if (attempt.phase === "archive-manager-open") {
        void completeInitialStartup(attempt);
      }
    })
      .then((stopListening) => {
        if (cancelled) {
          stopListening();
          return;
        }
        unlisten = stopListening;
        return runStartup();
      })
      .catch((error) => {
        console.error("Archive Manager lifecycle listener failed", error);
        if (!cancelled) {
          setStartupState({ message: "Archeion could not finish startup.", status: "error" });
        }
      });

    return () => {
      cancelled = true;
      startupAttemptRef.current = null;
      unlisten();
    };
  }, [completeInitialStartup, runStartup]);

  useLayoutEffect(() => {
    if (startupState.status === "app") {
      startupTrace.mark("shell");
    }
  }, [startupState.status]);

  useEffect(() => {
    if (startupState.status !== "app") {
      return;
    }

    void archiveStore.focusMainWindow();
    const windowStateController = new MainWindowStateController();
    void windowStateController.start();
    const stopNavigationTracking = startNavigationStateTracking(router);

    return () => {
      windowStateController.stop();
      stopNavigationTracking();
    };
  }, [startupState.status]);

  useEffect(() => {
    if (startupState.status === "error") {
      void archiveStore.focusMainWindow();
    }
  }, [startupState.status]);

  if (startupState.status === "loading" || startupState.status === "manager") {
    return <StartupLoading />;
  }

  if (startupState.status === "error") {
    return (
      <WindowFrame
        mode="startup"
        skipTarget={MAIN_CONTENT_ID}
        titlebar={<WindowTitlebar canMaximize />}
      >
        <StatusPage className="reader-status-page min-h-full" id={MAIN_CONTENT_ID} tabIndex={-1}>
          <h1>{startupState.message}</h1>
          <p data-tone="error" role="alert">
            Retry the startup window or quit Archeion.
          </p>
          <div className={statusActionsClass}>
            <Button
              onClick={() => {
                void hideMainWindowForStartup().then((hidden) => {
                  if (hidden) {
                    return runStartup();
                  }

                  setStartupState({
                    message: "Archive Manager window failed to open.",
                    status: "error",
                  });
                });
              }}
              variant="secondary"
            >
              Retry
            </Button>
            <Button onClick={() => void quitFromStartup()} variant="secondary">
              Quit
            </Button>
          </div>
        </StatusPage>
      </WindowFrame>
    );
  }

  return (
    <WindowFrame mode="main" skipTarget={MAIN_CONTENT_ID} titlebar={<WindowTitlebar canMaximize />}>
      <AppErrorBoundary>
        <AppUpdateRuntime />
        <LibraryStorageProvider storage={startupState.preparedArchive.storage}>
          <ArchiveGate
            initialFallback={<StartupLoadingContent />}
            preparedArchiveAtMount={{
              id: startupState.preparedArchive.archiveId,
              rootPath: startupState.preparedArchive.rootPath,
            }}
          >
            <QuickActionsProvider>
              <ReaderExitFrameContext
                value={{ frame: readerExitFrame, setFrame: setReaderExitFrame }}
              >
                <RouterProvider router={router} />
              </ReaderExitFrameContext>
            </QuickActionsProvider>
          </ArchiveGate>
        </LibraryStorageProvider>
      </AppErrorBoundary>
    </WindowFrame>
  );
}
