// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";

type MainStartupResult =
  | {
      preparedArchive: null;
      restoredReader: false;
      showArchiveManager: true;
    }
  | {
      preparedArchive: {
        archiveId: string;
        rootPath: string;
        storage: unknown;
      };
      restoredReader: boolean;
      showArchiveManager: false;
    };

type MainStartupOptions = {
  getPreferences?: () => { startupBehavior: string };
  onArchiveManagerOpened: () => void;
  restoreReaderRoute: () => Promise<boolean>;
  restoreWindowState?: () => Promise<boolean>;
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((promiseResolve, promiseReject) => {
    resolve = promiseResolve;
    reject = promiseReject;
  });
  return { promise, reject, resolve };
}

const mocks = vi.hoisted(() => ({
  focusMainWindow: vi.fn(async () => true),
  loadColdStartEpub: vi.fn<() => Promise<{ token: string; fileName: string } | null>>(
    async () => null,
  ),
  revealColdStartReaderWindow: vi.fn(async () => undefined),
  gatePreparations: [] as unknown[],
  getLibraryStorage: vi.fn(),
  getSnapshot: vi.fn(),
  initializeMainStartup: vi.fn<(options: MainStartupOptions) => Promise<MainStartupResult>>(),
  listener: null as (() => void) | null,
  navigate: vi.fn(async () => undefined),
  providerStorages: [] as unknown[],
  refreshActiveArchive: vi.fn(async () => true),
  windowMode: "main" as "about" | "archive-manager" | "main" | "settings" | "theme-manager",
  startUpdateRuntime: vi.fn(),
  stopUpdateRuntime: vi.fn(),
}));

vi.mock("../features/updates/AppUpdateRuntime", async () => {
  const { useEffect } = await import("react");
  return {
    AppUpdateRuntime: () => {
      useEffect(() => {
        mocks.startUpdateRuntime();
        return mocks.stopUpdateRuntime;
      }, []);
      return null;
    },
  };
});

vi.mock("react-router-dom", () => ({
  RouterProvider: () => <div data-testid="router" />,
}));
vi.mock("../components/AppErrorBoundary", () => ({
  AppErrorBoundary: ({ children }: { children: React.ReactNode }) => children,
}));
vi.mock("../components/WindowTitlebar", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../components/WindowTitlebar")>();
  return { ...actual, WindowTitlebar: () => null };
});
vi.mock("../features/archive/ArchiveGate", () => ({
  ArchiveGate: ({
    children,
    preparedArchiveAtMount,
  }: {
    children: React.ReactNode;
    preparedArchiveAtMount: unknown;
  }) => {
    mocks.gatePreparations.push(preparedArchiveAtMount);
    return children;
  },
}));
vi.mock("../features/archive/ArchiveManagerWindow", () => ({
  ArchiveManagerWindow: () => <main data-testid="archive-manager-root">Archive Manager</main>,
}));
vi.mock("../features/about/AboutWindow", () => ({
  AboutWindow: () => <main data-testid="about-root">About</main>,
}));
vi.mock("../features/archive/archiveManagerLifecycle", () => ({
  hideMainWindowForStartup: vi.fn(async () => true),
  listenForArchiveManagerClosed: vi.fn(async (listener: () => void) => {
    mocks.listener = listener;
    return () => undefined;
  }),
  quitFromStartup: vi.fn(async () => undefined),
}));
vi.mock("../features/quick-actions/QuickActionsProvider", () => ({
  QuickActionsProvider: ({ children }: { children: React.ReactNode }) => children,
}));
vi.mock("../features/settings/StandaloneSettingsWindow", () => ({
  SettingsWindow: () => <main data-testid="settings-root">Standalone Settings</main>,
}));
vi.mock("../features/themes/ThemeManagerWindow", () => ({
  ThemeManagerWindow: () => <main data-testid="theme-manager-root">Theme Manager</main>,
}));
vi.mock("../storage/LibraryStorageContext", () => ({
  LibraryStorageProvider: ({
    children,
    storage,
  }: {
    children: React.ReactNode;
    storage: unknown;
  }) => {
    mocks.providerStorages.push(storage);
    return children;
  },
}));
vi.mock("../storage/defaultLibraryStorage", () => ({
  getLibraryStorage: mocks.getLibraryStorage,
}));
vi.mock("../stores/archiveStore", () => ({
  archiveStore: {
    focusMainWindow: mocks.focusMainWindow,
    getSnapshot: mocks.getSnapshot,
    refreshActiveArchive: mocks.refreshActiveArchive,
  },
}));
const appearanceStartup = { ready: true, error: null };
vi.mock("../themes/appearanceRuntimeInstance", () => ({
  appearanceRuntime: {
    start: () => () => undefined,
    subscribe: () => () => undefined,
    getStartupSnapshot: () => appearanceStartup,
  },
}));
vi.mock("./navigationState", () => ({
  startNavigationStateTracking: () => () => undefined,
}));
vi.mock("./router", () => ({
  router: {
    navigate: mocks.navigate,
    state: { location: { pathname: "/" } },
    subscribe: vi.fn(() => () => undefined),
  },
}));
vi.mock("./startupController", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./startupController")>();
  return {
    ...actual,
    initializeMainStartup: mocks.initializeMainStartup,
    restoreRememberedReaderRoute: vi.fn(async () => false),
  };
});
vi.mock("./startupTrace", () => ({ startupTrace: { mark: vi.fn() } }));
vi.mock("./windowMode", () => ({
  resolveWindowMode: ({ coldStartEpub }: { coldStartEpub?: string | null } = {}) =>
    mocks.windowMode === "main" && coldStartEpub ? "standalone-reader" : mocks.windowMode,
}));
vi.mock("./StandaloneReaderStartup", async () => {
  const React = await import("react");
  return {
    StandaloneReaderStartup: ({ request }: { request: { fileName: string } | null }) => {
      React.useEffect(() => {
        void mocks.revealColdStartReaderWindow();
      }, []);
      return (
        <main className="reader-status-page">
          <h1>{request?.fileName ?? "Unable to read the launch request"}</h1>
        </main>
      );
    },
  };
});
vi.mock("./coldStartEpubClient", () => ({
  loadColdStartEpub: mocks.loadColdStartEpub,
  revealColdStartReaderWindow: mocks.revealColdStartReaderWindow,
}));
vi.mock("./windowState", () => ({
  MainWindowStateController: class MainWindowStateController {
    start = vi.fn(async () => undefined);
    stop = vi.fn();
  },
  restoreMainWindowState: vi.fn(async () => false),
}));

const archiveA = {
  archive: { id: "archive-a" },
  path: "D:\\archive-a",
  status: "ready" as const,
};
const archiveB = {
  archive: { id: "archive-b" },
  path: "D:\\archive-b",
  status: "ready" as const,
};

let root: Root | null = null;
let container: HTMLDivElement | null = null;

async function flushStartup(): Promise<void> {
  for (let index = 0; index < 6; index += 1) {
    await act(async () => Promise.resolve());
  }
}

async function renderApp(): Promise<void> {
  container = document.body.appendChild(document.createElement("div"));
  root = createRoot(container);
  await act(async () => root?.render(<App />));
  await flushStartup();
}

function managerStartup(): void {
  mocks.initializeMainStartup.mockImplementation(async ({ onArchiveManagerOpened }) => {
    onArchiveManagerOpened();
    return {
      preparedArchive: null,
      restoredReader: false,
      showArchiveManager: true,
    };
  });
}

function storageFor(label: string) {
  return { label, reset: vi.fn() };
}

beforeEach(() => {
  mocks.startUpdateRuntime.mockClear();
  mocks.stopUpdateRuntime.mockClear();
  mocks.focusMainWindow.mockClear();
  mocks.gatePreparations.length = 0;
  mocks.getLibraryStorage.mockReset();
  mocks.getSnapshot.mockReset();
  mocks.initializeMainStartup.mockReset();
  mocks.listener = null;
  mocks.navigate.mockClear();
  mocks.providerStorages.length = 0;
  mocks.refreshActiveArchive.mockReset();
  mocks.refreshActiveArchive.mockResolvedValue(true);
  mocks.windowMode = "main";
  mocks.loadColdStartEpub.mockReset();
  mocks.loadColdStartEpub.mockResolvedValue(null);
  mocks.revealColdStartReaderWindow.mockClear();
});

afterEach(() => {
  if (root) act(() => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

describe("App window mode and startup shell ownership", () => {
  it("holds all archive startup until a cold-launch request resolves, then shows only the selected EPUB", async () => {
    const request = deferred<{ token: string; fileName: string } | null>();
    mocks.loadColdStartEpub.mockReturnValue(request.promise);

    await renderApp();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(mocks.listener).toBeNull();
    expect(container?.querySelector('[data-window-frame="main"]')).toBeNull();
    expect(container?.querySelector('[data-testid="archive-manager-root"]')).toBeNull();

    await act(async () =>
      request.resolve({ token: "test-reader-token", fileName: "Story 日本語.epub" }),
    );
    await flushStartup();

    expect(container?.querySelector(".reader-status-page h1")?.textContent).toBe(
      "Story 日本語.epub",
    );
    expect(mocks.revealColdStartReaderWindow).toHaveBeenCalledOnce();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(mocks.listener).toBeNull();
    expect(mocks.providerStorages).toHaveLength(0);
    expect(mocks.gatePreparations).toHaveLength(0);
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
  });

  it("resumes ordinary archive startup when no native file-open request exists", async () => {
    const request = deferred<{ token: string; fileName: string } | null>();
    mocks.loadColdStartEpub.mockReturnValue(request.promise);
    managerStartup();

    await renderApp();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(container?.querySelector('[role="status"] span')?.textContent).toBe("Opening Archeion");

    await act(async () => request.resolve(null));
    await flushStartup();
    expect(mocks.initializeMainStartup).toHaveBeenCalledOnce();
  });

  it("mounts update scheduling only after normal usable startup, and tears it down", async () => {
    const startup = deferred<MainStartupResult>();
    mocks.initializeMainStartup.mockReturnValue(startup.promise);
    await renderApp();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
    startup.resolve({
      preparedArchive: { archiveId: "a", rootPath: "C:\\archive", storage: storageFor("a") },
      restoredReader: false,
      showArchiveManager: false,
    });
    await flushStartup();
    expect(mocks.startUpdateRuntime).toHaveBeenCalledOnce();
    act(() => root?.unmount());
    root = null;
    expect(mocks.stopUpdateRuntime).toHaveBeenCalledOnce();
  });
  it("mounts the Archive Manager root without the main application tree", async () => {
    mocks.windowMode = "archive-manager";

    await renderApp();

    expect(container?.querySelector('[data-testid="archive-manager-root"]')).not.toBeNull();
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(mocks.providerStorages).toHaveLength(0);
    expect(mocks.gatePreparations).toHaveLength(0);
    expect(mocks.focusMainWindow).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
  });

  it("mounts the standalone Settings root without the main application tree", async () => {
    mocks.windowMode = "settings";

    await renderApp();

    expect(container?.querySelector('[data-testid="settings-root"]')).not.toBeNull();
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(mocks.providerStorages).toHaveLength(0);
    expect(mocks.gatePreparations).toHaveLength(0);
    expect(mocks.focusMainWindow).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
  });

  it("mounts the Theme Manager root without the main application tree", async () => {
    mocks.windowMode = "theme-manager";

    await renderApp();

    expect(container?.querySelector('[data-testid="theme-manager-root"]')).not.toBeNull();
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(mocks.providerStorages).toHaveLength(0);
    expect(mocks.gatePreparations).toHaveLength(0);
    expect(mocks.focusMainWindow).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
  });

  it("mounts the standalone About root without the main application tree", async () => {
    mocks.windowMode = "about";

    await renderApp();

    expect(container?.querySelector('[data-testid="about-root"]')).not.toBeNull();
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
    expect(mocks.initializeMainStartup).not.toHaveBeenCalled();
    expect(mocks.providerStorages).toHaveLength(0);
    expect(mocks.gatePreparations).toHaveLength(0);
    expect(mocks.focusMainWindow).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
  });

  it("keeps startup failures on the dedicated status surface outside the Library shell", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    mocks.initializeMainStartup.mockRejectedValue(new Error("startup unavailable"));

    await renderApp();

    const status = container?.querySelector(".reader-status-page");
    expect(status).toBeInstanceOf(HTMLElement);
    expect(status?.tagName).toBe("MAIN");
    expect(status?.querySelector('[role="alert"]')).not.toBeNull();
    expect(
      Array.from(status?.querySelectorAll("button") ?? [], (button) => button.textContent),
    ).toEqual(["Retry", "Quit"]);
    expect(container?.querySelector('[data-window-frame="main"]')).toBeNull();
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
  });

  it("accepts an early close before the manager startup result commits", async () => {
    const startup = deferred<MainStartupResult>();
    const storage = storageFor("archive-b-storage");
    let publishArchiveManagerOpened: (() => void) | null = null;
    mocks.getSnapshot.mockReturnValue(archiveB);
    mocks.getLibraryStorage.mockResolvedValue(storage);
    mocks.initializeMainStartup.mockImplementation(({ onArchiveManagerOpened }) => {
      publishArchiveManagerOpened = onArchiveManagerOpened;
      return startup.promise;
    });

    await renderApp();

    expect(mocks.listener).not.toBeNull();
    expect(container?.textContent).toContain("Opening Archeion");
    expect(mocks.startUpdateRuntime).not.toHaveBeenCalled();
    expect(mocks.refreshActiveArchive).not.toHaveBeenCalled();

    act(() => mocks.listener?.());
    expect(mocks.refreshActiveArchive).not.toHaveBeenCalled();

    await act(async () => {
      publishArchiveManagerOpened?.();
      await Promise.resolve();
    });
    await flushStartup();

    expect(mocks.refreshActiveArchive).toHaveBeenCalledTimes(1);
    expect(mocks.getLibraryStorage).toHaveBeenCalledTimes(1);
    expect(storage.reset).toHaveBeenCalledTimes(1);
    expect(storage.reset).toHaveBeenCalledWith("D:\\archive-b");
    expect(mocks.navigate).toHaveBeenCalledTimes(1);
    expect(mocks.providerStorages.at(-1)).toBe(storage);
    expect(mocks.startUpdateRuntime).toHaveBeenCalledOnce();
    expect(mocks.gatePreparations.at(-1)).toEqual({
      id: "archive-b",
      rootPath: "D:\\archive-b",
    });
    expect(container?.querySelector('[data-testid="router"]')).not.toBeNull();

    startup.resolve({
      preparedArchive: null,
      restoredReader: false,
      showArchiveManager: true,
    });
    await flushStartup();

    expect(mocks.refreshActiveArchive).toHaveBeenCalledTimes(1);
    expect(storage.reset).toHaveBeenCalledTimes(1);
    expect(container?.querySelector('[data-testid="router"]')).not.toBeNull();
  });

  it("completes initial startup after the manager state has committed", async () => {
    const storage = storageFor("archive-b-storage");
    mocks.getSnapshot.mockReturnValue(archiveB);
    mocks.getLibraryStorage.mockResolvedValue(storage);
    managerStartup();

    await renderApp();
    expect(container?.textContent).toContain("Opening Archeion");

    await act(async () => {
      mocks.listener?.();
      await Promise.resolve();
    });
    await flushStartup();

    expect(mocks.refreshActiveArchive).toHaveBeenCalledTimes(1);
    expect(mocks.getLibraryStorage).toHaveBeenCalledTimes(1);
    expect(storage.reset).toHaveBeenCalledTimes(1);
    expect(mocks.providerStorages.at(-1)).toBe(storage);
    expect(mocks.gatePreparations.at(-1)).toEqual({
      id: "archive-b",
      rootPath: "D:\\archive-b",
    });
  });

  it("deduplicates close signals while initial completion is pending", async () => {
    const refresh = deferred<boolean>();
    const storage = storageFor("archive-b-storage");
    mocks.getSnapshot.mockReturnValue(archiveB);
    mocks.getLibraryStorage.mockResolvedValue(storage);
    mocks.refreshActiveArchive.mockReturnValue(refresh.promise);
    managerStartup();

    await renderApp();
    act(() => {
      mocks.listener?.();
      mocks.listener?.();
    });

    expect(mocks.refreshActiveArchive).toHaveBeenCalledTimes(1);
    expect(mocks.getLibraryStorage).not.toHaveBeenCalled();

    refresh.resolve(true);
    await flushStartup();

    expect(mocks.refreshActiveArchive).toHaveBeenCalledTimes(1);
    expect(mocks.getLibraryStorage).toHaveBeenCalledTimes(1);
    expect(storage.reset).toHaveBeenCalledTimes(1);
    expect(mocks.navigate).toHaveBeenCalledTimes(1);
    expect(mocks.providerStorages.filter((candidate) => candidate === storage)).toHaveLength(1);
  });

  it("keeps an early completion failure after the original startup promise resolves", async () => {
    const startup = deferred<MainStartupResult>();
    let publishArchiveManagerOpened: (() => void) | null = null;
    mocks.getSnapshot.mockReturnValue(archiveB);
    mocks.refreshActiveArchive.mockResolvedValue(false);
    mocks.initializeMainStartup.mockImplementation(({ onArchiveManagerOpened }) => {
      publishArchiveManagerOpened = onArchiveManagerOpened;
      return startup.promise;
    });

    await renderApp();
    act(() => mocks.listener?.());
    await act(async () => {
      publishArchiveManagerOpened?.();
      await Promise.resolve();
    });
    await flushStartup();

    expect(container?.textContent).toContain("Archeion could not open the selected archive.");
    expect(mocks.getLibraryStorage).not.toHaveBeenCalled();

    startup.resolve({
      preparedArchive: null,
      restoredReader: false,
      showArchiveManager: true,
    });
    await flushStartup();

    expect(container?.textContent).toContain("Archeion could not open the selected archive.");
    expect(container?.querySelector('[data-testid="router"]')).toBeNull();
  });

  it("ignores the startup-resume event after the app shell is mounted", async () => {
    const storage = storageFor("archive-a-storage");
    mocks.getSnapshot.mockReturnValue(archiveA);
    mocks.initializeMainStartup.mockResolvedValue({
      preparedArchive: {
        archiveId: "archive-a",
        rootPath: "D:\\archive-a",
        storage,
      },
      restoredReader: false,
      showArchiveManager: false,
    });

    await renderApp();
    act(() => mocks.listener?.());
    await flushStartup();

    expect(mocks.refreshActiveArchive).not.toHaveBeenCalled();
    expect(mocks.getLibraryStorage).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.providerStorages.at(-1)).toBe(storage);
    expect(container?.querySelector('[data-window-frame="main"]')).not.toBeNull();
    expect(container?.querySelector('[data-testid="router"]')).not.toBeNull();
    expect(container?.querySelector(".reader-status-page")).toBeNull();
  });

  it("prevents a pending completion from publishing after unmount", async () => {
    const refresh = deferred<boolean>();
    const storage = storageFor("archive-b-storage");
    mocks.getSnapshot.mockReturnValue(archiveB);
    mocks.getLibraryStorage.mockResolvedValue(storage);
    mocks.refreshActiveArchive.mockReturnValue(refresh.promise);
    managerStartup();

    await renderApp();
    act(() => mocks.listener?.());
    act(() => root?.unmount());
    root = null;

    refresh.resolve(true);
    await flushStartup();

    expect(mocks.getLibraryStorage).not.toHaveBeenCalled();
    expect(storage.reset).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.providerStorages).toHaveLength(0);
  });
});
