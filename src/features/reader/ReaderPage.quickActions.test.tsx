// @vitest-environment happy-dom
// @vitest-environment-options {"settings":{"enableIframePageLoading":true}}

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { QuickActionsProvider } from "../quick-actions/QuickActionsProvider";
import { ReaderArchiveSessionContext } from "../archive/readerArchiveSession";
import { LibraryPage } from "../library/LibraryPage";
import { createStorage as createLibraryStorage } from "../library/LibraryPage.testUtils";
import { installLibrarySidebarMedia } from "../library/librarySidebarMedia.testUtils";
import { WindowTitlebarAppActionsHost } from "../../components/WindowTitlebar";
import type { LibraryStorage } from "../../storage/LibraryStorage";
import { LibraryStorageContext } from "../../storage/useLibraryStorage";
import { archiveStore, type ArchiveState } from "../../stores/archiveStore";
import { appPreferencesStore } from "../../stores/appPreferencesStore";
import type { Book } from "../../types/book";
import type {
  BookmarkAnnotation,
  CreateBookmarkAnnotationInput,
  HighlightAnnotation,
} from "../../types/annotation";
import { ReaderPage, ReaderRoute } from "./ReaderPage";
import { createReaderLibrarySnapshotFixture } from "./readerLibrarySnapshot.testUtils";
import { MAIN_CONTENT_ID } from "../../components/SkipLink";
import type { ReaderSessionIdentity } from "./readerSession";
import type { ReaderNavigationHistorySnapshot } from "./readerNavigationHistory";
import type { ReaderPublicationSearchControllerState } from "./useReaderPublicationSearch";
import type { ReaderSeekMapState } from "./readerSeekMap";

const externalReaderMock = vi.hoisted(() => ({
  close: vi.fn(),
  read: vi.fn(),
}));

vi.mock("./externalReaderSource", () => ({
  closeStandaloneReaderWindow: externalReaderMock.close,
  readExternalReaderEpub: externalReaderMock.read,
}));

const viewerMock = vi.hoisted(() => ({
  closePublicationSearch: vi.fn(),
  historySnapshot: {
    backCount: 0,
    canGoBack: false,
    canGoForward: false,
    forwardCount: 0,
  } as ReaderNavigationHistorySnapshot,
  locationPublications: vi.fn(),
  deferInitialLocation: false,
  publishInitialLocation: null as (() => void) | null,
  navigateBack: vi.fn().mockResolvedValue(true),
  navigateForward: vi.fn().mockResolvedValue(true),
  navigateToLocation: vi.fn().mockResolvedValue(true),
  navigateToPublicationSearchResult: vi.fn().mockResolvedValue(true),
  navigateToSeekPercentage: vi.fn().mockResolvedValue(true),
  next: vi.fn().mockResolvedValue(undefined),
  previous: vi.fn().mockResolvedValue(undefined),
  nextPublicationSearchResult: vi.fn().mockResolvedValue(true),
  previousPublicationSearchResult: vi.fn().mockResolvedValue(true),
  publicationSearchState: {
    error: null,
    query: "",
    requestRevision: 0,
    results: [],
    selectedResult: null,
    status: "idle",
    truncated: false,
  } as ReaderPublicationSearchControllerState,
  onKeyDown: null as ((event: KeyboardEvent) => void) | null,
  publishNavigationHistory: null as ((snapshot: ReaderNavigationHistorySnapshot) => void) | null,
  publishPublicationSearch: null as
    ((state: ReaderPublicationSearchControllerState) => void) | null,
  publishSeekMap: null as ((state: ReaderSeekMapState) => void) | null,
  resolveAnnotationAnchor: vi.fn(),
  resolveSeekPreview: vi.fn((percentage: number) => ({
    chapterLabel: "Chapter 1",
    percentage,
  })),
  setPublicationSearchQuery: vi.fn(),
  teardown: vi.fn(),
}));

const navigationState = {
  chapters: [{ id: "chapter-1", href: "chapter-1", label: "Chapter 1", depth: 0 }],
  currentChapterId: "chapter-1",
  landmarks: [],
  pageReferences: [],
  status: "ready" as const,
};

vi.mock("./EpubViewer", async () => {
  const React = await import("react");

  return {
    EpubViewer: React.forwardRef(function MockEpubViewer(
      {
        onKeyDown,
        onLocationChange,
        onNavigationChange,
        onNavigationHistoryChange,
        onPublicationLayoutCapability,
        onPublicationSearchChange,
        onSeekMapChange,
        onReady,
        sessionIdentity,
      }: {
        onKeyDown: (event: KeyboardEvent) => void;
        onLocationChange: (location: {
          atEnd: boolean;
          atStart: boolean;
          cfi: string;
          rawPercentage: number;
          sectionCount: number;
        }) => void;
        onNavigationChange: (navigation: typeof navigationState) => void;
        onNavigationHistoryChange?: (snapshot: ReaderNavigationHistorySnapshot) => void;
        onPublicationLayoutCapability: (
          identity: ReaderSessionIdentity,
          capability: "fixed-layout" | "reflowable",
        ) => void;
        onPublicationSearchChange?: (state: ReaderPublicationSearchControllerState) => void;
        onSeekMapChange?: (state: ReaderSeekMapState) => void;
        onReady: (identity: ReaderSessionIdentity) => void;
        sessionIdentity: ReaderSessionIdentity;
        settings: { mode: "continuous" | "paged" };
      },
      ref: React.ForwardedRef<unknown>,
    ) {
      React.useImperativeHandle(ref, () => ({
        closePublicationSearch: viewerMock.closePublicationSearch,
        getNavigationHistorySnapshot: () => viewerMock.historySnapshot,
        navigateBack: viewerMock.navigateBack,
        navigateForward: viewerMock.navigateForward,
        navigateToChapter: vi.fn().mockResolvedValue(true),
        navigateToNavigationItem: vi.fn().mockResolvedValue(true),
        navigateToLocation: viewerMock.navigateToLocation,
        navigateToPublicationSearchResult: viewerMock.navigateToPublicationSearchResult,
        navigateToSeekPercentage: viewerMock.navigateToSeekPercentage,
        nextPublicationSearchResult: viewerMock.nextPublicationSearchResult,
        previousPublicationSearchResult: viewerMock.previousPublicationSearchResult,
        setPublicationSearchQuery: viewerMock.setPublicationSearchQuery,
        next: viewerMock.next,
        previous: viewerMock.previous,
        resolveAnnotationAnchor: viewerMock.resolveAnnotationAnchor,
        resolveSeekPreview: viewerMock.resolveSeekPreview,
        teardown: viewerMock.teardown,
      }));
      const initialCallbacks = React.useRef({
        onLocationChange,
        onNavigationChange,
        onNavigationHistoryChange,
        onPublicationLayoutCapability,
        onPublicationSearchChange,
        onSeekMapChange,
        onReady,
        sessionIdentity,
      });

      React.useEffect(() => {
        viewerMock.onKeyDown = onKeyDown;
        return () => {
          if (viewerMock.onKeyDown === onKeyDown) {
            viewerMock.onKeyDown = null;
          }
        };
      }, [onKeyDown]);

      React.useEffect(() => {
        viewerMock.publishNavigationHistory = onNavigationHistoryChange ?? null;
        onNavigationHistoryChange?.(viewerMock.historySnapshot);
        return () => {
          if (viewerMock.publishNavigationHistory === onNavigationHistoryChange) {
            viewerMock.publishNavigationHistory = null;
          }
        };
      }, [onNavigationHistoryChange]);

      React.useEffect(() => {
        viewerMock.publishPublicationSearch = onPublicationSearchChange ?? null;
        onPublicationSearchChange?.(viewerMock.publicationSearchState);
        return () => {
          if (viewerMock.publishPublicationSearch === onPublicationSearchChange) {
            viewerMock.publishPublicationSearch = null;
          }
        };
      }, [onPublicationSearchChange]);

      React.useEffect(() => {
        viewerMock.publishSeekMap = onSeekMapChange ?? null;
        onSeekMapChange?.({ status: "pending" });
        return () => {
          if (viewerMock.publishSeekMap === onSeekMapChange) {
            viewerMock.publishSeekMap = null;
          }
        };
      }, [onSeekMapChange]);

      React.useEffect(() => {
        const callbacks = initialCallbacks.current;
        callbacks.onNavigationChange(navigationState);
        callbacks.onPublicationLayoutCapability(callbacks.sessionIdentity, "reflowable");
        const initialLocation = {
          atEnd: false,
          atStart: false,
          cfi: "epubcfi(/6/4)",
          rawPercentage: 0.2,
          sectionCount: 10,
        };
        const publish = () => {
          viewerMock.locationPublications(initialLocation);
          callbacks.onLocationChange(initialLocation);
        };
        if (viewerMock.deferInitialLocation) viewerMock.publishInitialLocation = publish;
        else publish();
        callbacks.onReady(callbacks.sessionIdentity);
      }, []);

      return (
        <div className="epub-viewer">
          <div className="epub-viewer__stage">
            <iframe data-testid="epub-viewer" title="EPUB rendition" />
          </div>
          <button
            aria-hidden="true"
            className="epub-viewer__click-zone epub-viewer__click-zone--previous"
            tabIndex={-1}
            type="button"
          />
          <button
            aria-hidden="true"
            className="epub-viewer__click-zone epub-viewer__click-zone--next"
            tabIndex={-1}
            type="button"
          />
        </div>
      );
    }),
  };
});

// These tests exercise ReaderPage actions and annotation navigation, not the
// Suspense boundary. Render the real panel synchronously so its module promise
// cannot settle after the interaction's act() scope.
vi.mock("./LazyReaderAnnotationsPanel", async () => {
  const { ReaderAnnotationsPanel } = await import("./ReaderAnnotationsPanel");
  return { LazyReaderAnnotationsPanel: ReaderAnnotationsPanel };
});

vi.mock("./LazyReaderSearchPanel", async () => {
  const { ReaderSearchPanel } = await import("./ReaderSearchPanel");
  return { LazyReaderSearchPanel: ReaderSearchPanel };
});

vi.mock("../archive/useArchive", () => ({
  useArchive: () => archiveState,
}));

const readyArchive: ArchiveState = {
  status: "ready",
  path: "D:\\Books",
  archive: {
    id: "archive-books",
    displayName: "Books",
    rootPath: "D:\\Books",
    createdAt: "1",
    lastOpenedAt: "2",
  },
  archives: [
    {
      id: "archive-books",
      displayName: "Books",
      rootPath: "D:\\Books",
      createdAt: "1",
      lastOpenedAt: "2",
    },
  ],
  error: null,
  watcherError: null,
};

let archiveState: ArchiveState = readyArchive;

const book: Book = {
  addedAt: "2026-07-01T00:00:00.000Z",
  fileName: "book.epub",
  id: "book",
  isFavorite: false,
  originalTitle: "Book",
  updatedAt: "2026-07-01T00:00:00.000Z",
};

let root: Root | null = null;
let container: HTMLDivElement | null = null;

function createStorage(): LibraryStorage {
  return {
    ...createReaderLibrarySnapshotFixture([book]),
    flushPendingWrites: vi.fn().mockResolvedValue(undefined),
    loadBookFile: vi.fn().mockResolvedValue(new Blob(["epub"])),
    listAnnotations: vi.fn().mockResolvedValue([]),
    createAnnotation: vi.fn(),
    updateBookmarkAnnotation: vi.fn(),
    updateHighlightAnnotation: vi.fn(),
    deleteAnnotation: vi.fn(),
    listBooks: vi.fn().mockResolvedValue([book]),
    updateBook: vi.fn().mockImplementation(async (_id, changes) => ({ ...book, ...changes })),
  } as unknown as LibraryStorage;
}

function setInputValue(input: HTMLInputElement, value: string): void {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

async function renderReader(
  storage: LibraryStorage = createStorage(),
  returnHref = "/?view=favorites&archiveId=archive-books",
  routeBook: Book = book,
) {
  const returnContext = {
    archiveId: "archive-books",
    focusBookId: "book",
    href: returnHref,
    label: "Favorites",
    query: "favorite",
    scrollTop: 180,
  };
  const router = createMemoryRouter(
    [
      {
        HydrateFallback: () => null,
        path: "/reader/:bookId",
        element: <ReaderRoute />,
        loader: () => routeBook,
      },
      { path: "/", element: <div data-testid="library" /> },
    ],
    {
      initialEntries: [
        {
          pathname: "/reader/book",
          state: { readerReturnContext: returnContext },
        },
      ],
    },
  );
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);

  await act(async () => {
    root?.render(
      <LibraryStorageContext.Provider value={storage}>
        <QuickActionsProvider>
          <RouterProvider router={router} />
        </QuickActionsProvider>
      </LibraryStorageContext.Provider>,
    );
  });

  for (let attempt = 0; attempt < 12; attempt += 1) {
    if (container.querySelector(".reader-page")) {
      break;
    }
    await act(async () => {
      await new Promise((resolve) => window.setTimeout(resolve, 0));
    });
  }

  return { container, returnContext, router };
}

function hideToolbar(rendered: Awaited<ReturnType<typeof renderReader>>): void {
  const toggle = rendered.container.querySelector<HTMLButtonElement>(
    'button[aria-label="Hide Reader toolbar"]',
  );
  if (!toggle) throw new Error("Reader toolbar visibility toggle was not rendered.");
  act(() => toggle.click());
}

async function openPalette(): Promise<HTMLInputElement> {
  const target = container?.querySelector<HTMLElement>(".reader-page");
  if (!target) {
    throw new Error("Reader page was not rendered.");
  }

  await act(async () => {
    target.dispatchEvent(
      new KeyboardEvent("keydown", {
        bubbles: true,
        cancelable: true,
        ctrlKey: true,
        key: "p",
        shiftKey: true,
      }),
    );
  });

  return openPaletteSearch();
}

async function openPaletteSearch(): Promise<HTMLInputElement> {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    const input = document.querySelector<HTMLInputElement>(
      '.quick-actions input[placeholder="Type a command…"]',
    );
    if (input) {
      return input;
    }
    await act(async () => {
      await new Promise((resolve) => window.setTimeout(resolve, 10));
    });
  }

  throw new Error("Quick Actions search was not rendered.");
}

function getRenditionFrame(): HTMLIFrameElement {
  const frame = container?.querySelector<HTMLIFrameElement>('iframe[data-testid="epub-viewer"]');
  if (!frame?.contentDocument?.body || !frame.contentWindow) {
    throw new Error("EPUB rendition document was not rendered.");
  }
  return frame;
}

function createRenditionTarget<K extends keyof HTMLElementTagNameMap>(
  tagName: K,
): HTMLElementTagNameMap[K] {
  const frame = getRenditionFrame();
  const target = frame.contentDocument!.createElement(tagName);
  frame.contentDocument!.body.append(target);
  return target;
}

function dispatchRenditionShortcut(
  target: HTMLElement,
  init: KeyboardEventInit = { ctrlKey: true, key: "p", shiftKey: true },
): KeyboardEvent {
  const view = target.ownerDocument.defaultView;
  if (!view) {
    throw new Error("EPUB rendition window was not available.");
  }

  const event = new view.KeyboardEvent("keydown", {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.addEventListener(
    "keydown",
    (forwardedEvent) => viewerMock.onKeyDown?.(forwardedEvent as KeyboardEvent),
    { once: true },
  );
  target.dispatchEvent(event);
  return event;
}

function publishNavigationHistory(snapshot: ReaderNavigationHistorySnapshot): void {
  viewerMock.historySnapshot = snapshot;
  act(() => {
    viewerMock.publishNavigationHistory?.(snapshot);
  });
}

function publishPublicationSearch(state: ReaderPublicationSearchControllerState): void {
  viewerMock.publicationSearchState = state;
  act(() => {
    viewerMock.publishPublicationSearch?.(state);
  });
}

function publishSeekMap(state: ReaderSeekMapState): void {
  act(() => {
    viewerMock.publishSeekMap?.(state);
  });
}

beforeEach(() => {
  archiveState = readyArchive;
  externalReaderMock.read.mockReset().mockResolvedValue(new Blob(["epub"]));
  externalReaderMock.close.mockReset().mockResolvedValue(undefined);
  viewerMock.closePublicationSearch.mockReset();
  viewerMock.historySnapshot = {
    backCount: 0,
    canGoBack: false,
    canGoForward: false,
    forwardCount: 0,
  };
  viewerMock.locationPublications.mockReset();
  viewerMock.deferInitialLocation = false;
  viewerMock.publishInitialLocation = null;
  viewerMock.navigateBack.mockReset().mockResolvedValue(true);
  viewerMock.navigateForward.mockReset().mockResolvedValue(true);
  viewerMock.navigateToLocation.mockReset().mockResolvedValue(true);
  viewerMock.navigateToPublicationSearchResult.mockReset().mockResolvedValue(true);
  viewerMock.navigateToSeekPercentage.mockReset().mockResolvedValue(true);
  viewerMock.next.mockReset().mockResolvedValue(undefined);
  viewerMock.previous.mockReset().mockResolvedValue(undefined);
  viewerMock.nextPublicationSearchResult.mockReset().mockResolvedValue(true);
  viewerMock.previousPublicationSearchResult.mockReset().mockResolvedValue(true);
  viewerMock.publicationSearchState = {
    error: null,
    query: "",
    requestRevision: 0,
    results: [],
    selectedResult: null,
    status: "idle",
    truncated: false,
  };
  viewerMock.publishNavigationHistory = null;
  viewerMock.publishPublicationSearch = null;
  viewerMock.publishSeekMap = null;
  viewerMock.resolveSeekPreview.mockClear();
  viewerMock.setPublicationSearchQuery.mockReset().mockImplementation((query: string) => {
    publishPublicationSearch({
      error: null,
      query,
      requestRevision: viewerMock.publicationSearchState.requestRevision + 1,
      results: [],
      selectedResult: null,
      status: query.trim() ? "searching" : "idle",
      truncated: false,
    });
  });
  viewerMock.resolveAnnotationAnchor.mockReset().mockImplementation(async (annotation) => ({
    chapterHref: annotation.chapterHref,
    cfiRange: annotation.cfiRange,
    kind: "resolved",
    strategy: "exact-cfi",
  }));
  viewerMock.teardown.mockReset();
  vi.spyOn(archiveStore, "getSnapshot").mockReturnValue(readyArchive);
  vi.spyOn(archiveStore, "subscribe").mockReturnValue(() => true);
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => {
    callback(0);
    return 1;
  });
});

afterEach(async () => {
  if (root) {
    act(() => root?.unmount());
  }
  container?.remove();
  root = null;
  container = null;
  vi.restoreAllMocks();
  document.body.innerHTML = "";
  await appPreferencesStore.update({ keyboard: { shortcuts: {} } });
});

describe("ReaderPage Quick Actions", () => {
  it("opens a temporary EPUB with no archive or storage provider and no persistence commands", async () => {
    archiveState = { status: "setup", path: null, error: null, archives: [] };
    vi.spyOn(archiveStore, "getSnapshot").mockReturnValue(archiveState);
    const initializeArchive = vi.spyOn(archiveStore, "initialize");
    const router = createMemoryRouter(
      [
        {
          path: "/",
          HydrateFallback: () => null,
          loader: () => null,
          element: (
            <ReaderPage
              externalSession={{ token: "opaque-session-token", fileName: "日本語.epub" }}
            />
          ),
        },
      ],
      { initialEntries: ["/"] },
    );
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    await act(async () => {
      root?.render(
        <QuickActionsProvider>
          <RouterProvider router={router} />
        </QuickActionsProvider>,
      );
    });

    expect(externalReaderMock.read).toHaveBeenCalledExactlyOnceWith("opaque-session-token");
    expect(container.querySelector('[data-testid="epub-viewer"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="Bookmark"]')).toBeNull();
    expect(container.querySelector('[aria-label="Annotations"]')).toBeNull();
    expect(container.querySelector('[aria-label="Book navigation"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="Find in book"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="Reader settings"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="Close Reader"]')).not.toBeNull();
    expect(initializeArchive).not.toHaveBeenCalled();

    const palette = await openPalette();
    expect(palette).toBeInstanceOf(HTMLInputElement);
    const commandLabels = Array.from(
      document.querySelectorAll<HTMLElement>(".quick-actions [role=option]"),
    ).map((element) => element.textContent);
    expect(commandLabels.join(" ")).not.toMatch(
      /toggle bookmark|toggle annotations|go to library/i,
    );
    await act(async () => {
      palette.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    await act(async () => {
      container?.querySelector<HTMLButtonElement>('[aria-label="Close Reader"]')?.click();
    });
    expect(externalReaderMock.close).toHaveBeenCalledExactlyOnceWith("opaque-session-token");
    expect(viewerMock.teardown).not.toHaveBeenCalled();
    expect(router.state.location.pathname).toBe("/");
  });

  it("keeps a tracked external EPUB usable when saving or closing fails and allows retry", async () => {
    archiveState = { status: "setup", path: null, error: null, archives: [] };
    vi.spyOn(archiveStore, "getSnapshot").mockReturnValue(archiveState);
    const initializeArchive = vi.spyOn(archiveStore, "initialize");
    const trackedBook = { ...book, progressCfi: "epubcfi(/6/4)", progressPercent: 42 };
    const storage = { ...createStorage(), ...createReaderLibrarySnapshotFixture([trackedBook]) };
    const router = createMemoryRouter(
      [
        {
          path: "/",
          HydrateFallback: () => null,
          loader: () => null,
          element: (
            <ReaderPage
              externalSession={{ token: "tracked-session-token", fileName: "日本語.epub" }}
              managedBook={trackedBook}
            />
          ),
        },
      ],
      { initialEntries: ["/"] },
    );
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    await act(async () => {
      root?.render(
        <LibraryStorageContext.Provider value={storage}>
          <ReaderArchiveSessionContext value={{ archiveId: "archive-books", rootPath: "D:/Books" }}>
            <QuickActionsProvider>
              <RouterProvider router={router} />
            </QuickActionsProvider>
          </ReaderArchiveSessionContext>
        </LibraryStorageContext.Provider>,
      );
    });

    expect(externalReaderMock.read).toHaveBeenCalledExactlyOnceWith("tracked-session-token");
    expect(storage.loadBookFile).not.toHaveBeenCalled();
    expect(storage.listAnnotations).toHaveBeenCalled();
    expect(container.querySelector('[aria-label="Bookmark"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="Annotations"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="Close Reader"]')).not.toBeNull();
    expect(initializeArchive).not.toHaveBeenCalled();

    const close = container.querySelector<HTMLButtonElement>('[aria-label="Close Reader"]')!;
    const viewer = container.querySelector('[data-testid="epub-viewer"]');
    const flush = vi.mocked(storage.flushPendingWrites);
    flush.mockRejectedValueOnce(new Error("Save failed"));
    await act(async () => close.click());
    expect(externalReaderMock.close).not.toHaveBeenCalled();
    expect(container.querySelector("[role=alert]")?.textContent).toContain(
      "Could not save changes",
    );
    expect(container.querySelector('[data-testid="epub-viewer"]')).toBe(viewer);

    let releaseSave!: () => void;
    const pendingSave = new Promise<void>((resolve) => {
      releaseSave = resolve;
    });
    flush.mockReturnValueOnce(pendingSave);
    externalReaderMock.close.mockRejectedValueOnce(new Error("Native close failed"));
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    await act(async () => {
      close.click();
      close.click();
    });
    expect(externalReaderMock.close).not.toHaveBeenCalled();
    await act(async () => releaseSave());
    expect(externalReaderMock.close).toHaveBeenCalledExactlyOnceWith("tracked-session-token");
    expect(container.querySelector("[role=alert]")?.textContent).toContain(
      "Could not close Reader",
    );
    expect(container.querySelector('[data-testid="epub-viewer"]')).toBe(viewer);
    expect(viewerMock.teardown).not.toHaveBeenCalled();
    expect(log).toHaveBeenCalledWith("Unable to close standalone Reader", expect.any(Error));
    expect(container.textContent).not.toContain("Return to Library");

    await act(async () => close.click());
    expect(externalReaderMock.close).toHaveBeenCalledTimes(2);
    expect(externalReaderMock.close).toHaveBeenLastCalledWith("tracked-session-token");
    expect(viewerMock.teardown).not.toHaveBeenCalled();
    expect(router.state.location.pathname).toBe("/");
  });

  it("keeps missing-file recovery inside the Reader destination without acquiring a source", async () => {
    const storage = createStorage();
    const rendered = await renderReader(storage, "/", { ...book, isFileMissing: true });
    expect(rendered.container.querySelector(".reader-page #reader-toolbar")).not.toBeNull();
    expect(
      rendered.container.querySelector("[data-reader-stage] [role='alert']")?.textContent,
    ).toContain("Book file missing");
    expect(rendered.container.querySelector(".reader-status-page")).toBeNull();
    expect(storage.loadBookFile).not.toHaveBeenCalled();
  });
  it("waits for the first reading position after the book opens before showing progress", async () => {
    viewerMock.deferInitialLocation = true;
    const { container } = await renderReader(createStorage());
    const toolbar = container.querySelector("#reader-toolbar");

    expect(container.querySelector('[role="status"][aria-label="Opening book"]')).toBeNull();
    expect(toolbar?.textContent).not.toContain("Book 0.0%");
    expect(container.querySelector("[data-reader-progress]")).toBeNull();

    await act(async () => viewerMock.publishInitialLocation?.());

    expect(toolbar?.textContent).toContain("Book 20.0%");
    expect(container.querySelector("[data-reader-progress]")?.getAttribute("aria-valuenow")).toBe(
      "20",
    );
  });

  it("keeps one themed destination and stage through slow source acquisition and retry", async () => {
    let reject!: (error: Error) => void;
    const firstSource = new Promise<Blob>((_accept, fail) => {
      reject = fail;
    });
    const storage = createStorage();
    vi.mocked(storage.loadBookFile).mockReturnValueOnce(firstSource);
    const rendered = await renderReader(storage);
    const shell = rendered.container.querySelector(".reader-page");
    const stage = rendered.container.querySelector("[data-reader-stage]");
    expect(stage?.querySelector('[role="status"][aria-label="Opening book"]')).not.toBeNull();
    expect(rendered.container.querySelector(".reader-status-page")).toBeNull();
    expect(rendered.container.querySelector("#reader-toolbar")).not.toBeNull();
    await act(async () => {
      reject(new Error("missing file"));
      await firstSource.catch(() => undefined);
    });
    expect(rendered.container.querySelector(".reader-page")).toBe(shell);
    expect(rendered.container.querySelector("[data-reader-stage]")).toBe(stage);
    expect(stage?.querySelector('[role="alert"]')?.textContent).toContain(
      "EPUB could not be opened",
    );
    const retry = Array.from(stage!.querySelectorAll("button")).find(
      (button) => button.textContent === "Try again",
    )!;
    await act(async () => retry.click());
    expect(rendered.container.querySelector("[data-reader-stage]")).toBe(stage);
    expect(stage?.querySelector('[role="alert"]')).toBeNull();
  });

  it("reads book layout from the library snapshot and saves Appearance intent immediately", async () => {
    const snapshots = createReaderLibrarySnapshotFixture([
      { ...book, readerPresentation: "publisher" },
    ]);
    const storage = { ...createStorage(), ...snapshots };
    storage.updateBook = vi.fn(async (id, changes) => {
      const next = {
        ...snapshots.getLibrarySnapshot().books.find((entry) => entry.id === id)!,
        ...changes,
      };
      snapshots.publishBooks([next]);
      return next;
    });
    const rendered = await renderReader(storage);
    await act(async () =>
      rendered.container
        .querySelector<HTMLButtonElement>('button[aria-label="Reader settings"]')!
        .click(),
    );
    const group = rendered.container.querySelector('[aria-label="Book layout"]')!;
    expect(group.querySelectorAll('[role="radio"]')[1].getAttribute("aria-checked")).toBe("true");
    await act(async () => group.querySelector<HTMLButtonElement>('[role="radio"]')!.click());
    expect(storage.updateBook).toHaveBeenCalledWith("book", { readerPresentation: "archeion" });
    expect(group.querySelectorAll('[role="radio"]')[0].getAttribute("aria-checked")).toBe("true");
    await act(async () => snapshots.publishBooks([{ ...book, readerPresentation: "publisher" }]));
    expect(group.querySelectorAll('[role="radio"]')[1].getAttribute("aria-checked")).toBe("true");
  });

  it("removes Library titlebar ownership on the real Reader route and restores a fresh composition on return", async () => {
    const media = installLibrarySidebarMedia(false);
    window.sessionStorage.clear();
    const storage = { ...createLibraryStorage(), ...createStorage() };
    const router = createMemoryRouter(
      [
        { path: "/", element: <LibraryPage /> },
        {
          path: "/reader/:bookId",
          element: <ReaderRoute />,
          loader: () => book,
          HydrateFallback: () => null,
        },
      ],
      { initialEntries: ["/"] },
    );
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    try {
      await act(async () =>
        root?.render(
          <LibraryStorageContext.Provider value={storage}>
            <QuickActionsProvider>
              <header className="window-titlebar">
                <WindowTitlebarAppActionsHost />
              </header>
              <RouterProvider router={router} />
            </QuickActionsProvider>
          </LibraryStorageContext.Provider>,
        ),
      );
      const collapse = container.querySelector<HTMLButtonElement>(
        '[aria-label="Collapse sidebar"]',
      )!;
      act(() => {
        collapse.focus();
        collapse.click();
      });
      expect(container.querySelector('[data-window-titlebar-presentation="split"]')).not.toBeNull();
      await act(async () => {
        await router.navigate("/reader/book");
      });
      expect(container.querySelector(".reader-page")).not.toBeNull();
      expect(container.querySelector(".library-titlebar-composition")).toBeNull();
      expect(container.querySelector('[data-window-titlebar-presentation="split"]')).toBeNull();
      expect(container.querySelector(".window-titlebar__app-actions")?.childElementCount).toBe(0);
      const readerControl = container.querySelector<HTMLButtonElement>("#reader-toolbar button")!;
      act(() => readerControl.focus());
      await act(async () => {
        await router.navigate("/");
      });
      expect(container.querySelector(".reader-page")).toBeNull();
      expect(container.querySelectorAll(".library-titlebar-composition")).toHaveLength(1);
      expect(
        container.querySelectorAll('[data-window-titlebar-presentation="split"]'),
      ).toHaveLength(1);
      const expand = container.querySelector<HTMLButtonElement>('[aria-label="Expand sidebar"]')!;
      expect(expand).not.toBe(collapse);
      expect(document.activeElement).not.toBe(collapse);
      act(() => {
        expand.focus();
        expand.click();
      });
      expect(document.activeElement).toBe(
        container.querySelector('[aria-label="Collapse sidebar"]'),
      );
      expect(container.querySelector(".library-titlebar-composition__wordmark")?.textContent).toBe(
        "Archeion",
      );
    } finally {
      media.restore();
      window.sessionStorage.clear();
    }
  });

  it("tracks the rendered Reader toolbar height as the host safe-area clearance", async () => {
    const originalResizeObserver = globalThis.ResizeObserver;
    const resizeCallbacks: ResizeObserverCallback[] = [];
    let toolbarHeight = 68;

    class ResizeObserverMock {
      constructor(callback: ResizeObserverCallback) {
        resizeCallbacks.push(callback);
      }
      disconnect = vi.fn();
      observe = vi.fn();
      unobserve = vi.fn();
    }

    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.id === "reader-toolbar") {
        return new DOMRect(0, 0, 1200, toolbarHeight);
      }
      return new DOMRect();
    });
    globalThis.ResizeObserver = ResizeObserverMock as unknown as typeof ResizeObserver;

    try {
      const rendered = await renderReader();
      const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;
      const toolbar = rendered.container.querySelector<HTMLElement>("#reader-toolbar")!;

      expect(reader.style.getPropertyValue("--reader-toolbar-height")).toBe("68px");
      expect(reader.getAttribute("data-toolbar-expanded")).toBe("true");

      toolbarHeight = 74;
      act(() => resizeCallbacks[0]?.([], {} as ResizeObserver));
      expect(reader.style.getPropertyValue("--reader-toolbar-height")).toBe("74px");

      toolbarHeight = 52;
      act(() => resizeCallbacks[0]?.([], {} as ResizeObserver));
      expect(reader.style.getPropertyValue("--reader-toolbar-height")).toBe("52px");
      expect(toolbar).toBeInstanceOf(HTMLElement);
    } finally {
      globalThis.ResizeObserver = originalResizeObserver;
    }
  });

  it.each(["paged", "continuous"] as const)(
    "opens Contents without changing %s Reader geometry or position",
    async (mode) => {
      const original = appPreferencesStore.getSnapshot();

      try {
        await act(async () => {
          await appPreferencesStore.update({ reader: { ...original.reader, mode } });
        });
        const rendered = await renderReader();
        const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;
        const viewer = rendered.container.querySelector<HTMLElement>(".epub-viewer")!;
        const stage = rendered.container.querySelector<HTMLElement>(".epub-viewer__stage")!;
        const toolbar = rendered.container.querySelector<HTMLElement>("#reader-toolbar")!;
        const previousZone = rendered.container.querySelector<HTMLElement>(
          ".epub-viewer__click-zone--previous",
        )!;
        const nextZone = rendered.container.querySelector<HTMLElement>(
          ".epub-viewer__click-zone--next",
        )!;
        const tocButton = rendered.container.querySelector<HTMLButtonElement>(
          'button[aria-label="Book navigation"]',
        )!;
        const geometry = new Map<HTMLElement, DOMRect>([
          [reader, new DOMRect(0, 0, 1200, 800)],
          [viewer, new DOMRect(0, 54, 1200, 746)],
          [stage, new DOMRect(0, 54, 1200, 746)],
          [toolbar, new DOMRect(0, 0, 1200, 52)],
          [previousZone, new DOMRect(0, 54, 48, 746)],
          [nextZone, new DOMRect(1152, 54, 48, 746)],
        ]);

        for (const [element, bounds] of geometry) {
          element.getBoundingClientRect = () => bounds;
        }
        reader.scrollTop = 73;
        stage.scrollTop = mode === "continuous" ? 412 : 0;
        const before = Array.from(geometry.keys(), (element) => element.getBoundingClientRect());
        const readerScrollTop = reader.scrollTop;
        const renditionScrollTop = stage.scrollTop;

        await act(async () => tocButton.click());
        await vi.waitFor(() =>
          expect(rendered.container.querySelector("#reader-publication-navigation")).toBeInstanceOf(
            HTMLElement,
          ),
        );

        expect(rendered.container.querySelector(".reader-page")).toBe(reader);
        expect(rendered.container.querySelector(".epub-viewer")).toBe(viewer);
        expect(rendered.container.querySelector(".epub-viewer__stage")).toBe(stage);
        expect(rendered.container.querySelector("#reader-toolbar")).toBe(toolbar);
        expect(rendered.container.querySelector(".epub-viewer__click-zone--previous")).toBe(
          previousZone,
        );
        expect(rendered.container.querySelector(".epub-viewer__click-zone--next")).toBe(nextZone);
        expect(Array.from(geometry.keys(), (element) => element.getBoundingClientRect())).toEqual(
          before,
        );
        expect(reader.scrollTop).toBe(readerScrollTop);
        expect(stage.scrollTop).toBe(renditionScrollTop);
        expect(viewerMock.locationPublications).toHaveBeenCalledTimes(1);
        expect(viewerMock.locationPublications).toHaveBeenLastCalledWith(
          expect.objectContaining({ cfi: "epubcfi(/6/4)", rawPercentage: 0.2 }),
        );
      } finally {
        await act(async () => {
          await appPreferencesStore.update(original);
        });
      }
    },
  );

  it("keeps Quick Actions shortcut-only in Reader chrome", async () => {
    const rendered = await renderReader();

    expect(rendered.container.querySelector('button[aria-label="Quick Actions"]')).toBeNull();
    expect(await openPalette()).toBe(document.activeElement);
  });

  it("does not register or react to the Library sidebar command", async () => {
    const rendered = await renderReader();
    const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;
    const event = new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      ctrlKey: true,
      key: "b",
    });

    expect(rendered.container.querySelector(".app-shell")).toBeNull();
    expect(rendered.container.querySelector(".page-shell")).toBeNull();
    expect(rendered.container.querySelector(".sidebar")).toBeNull();
    expect(rendered.container.querySelector(".library-titlebar-composition")).toBeNull();

    act(() => reader.dispatchEvent(event));
    expect(event.defaultPrevented).toBe(false);

    const search = await openPalette();
    await act(async () => setInputValue(search, "sidebar"));
    expect(document.querySelector('[role="option"]')).toBeNull();
  });

  it("drives toolbar history availability and replay from the current history owner snapshot", async () => {
    const rendered = await renderReader();
    const back = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Back in reading history"]',
    )!;
    const forward = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Forward in reading history"]',
    )!;

    expect(back.getAttribute("aria-disabled")).toBe("true");
    expect(forward.getAttribute("aria-disabled")).toBe("true");

    publishNavigationHistory({
      backCount: 1,
      canGoBack: true,
      canGoForward: false,
      forwardCount: 0,
    });

    expect(back.getAttribute("aria-disabled")).not.toBe("true");
    expect(forward.getAttribute("aria-disabled")).toBe("true");

    await act(async () => {
      back.click();
      await Promise.resolve();
    });
    expect(viewerMock.navigateBack).toHaveBeenCalledTimes(1);

    publishNavigationHistory({
      backCount: 0,
      canGoBack: false,
      canGoForward: true,
      forwardCount: 1,
    });
    expect(back.getAttribute("aria-disabled")).toBe("true");
    expect(forward.getAttribute("aria-disabled")).not.toBe("true");

    await act(async () => {
      forward.click();
      await Promise.resolve();
    });
    expect(viewerMock.navigateForward).toHaveBeenCalledTimes(1);
  });

  it("disables history controls when the Reader history owner resets for replacement", async () => {
    const rendered = await renderReader();
    const back = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Back in reading history"]',
    )!;
    const forward = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Forward in reading history"]',
    )!;

    publishNavigationHistory({
      backCount: 2,
      canGoBack: true,
      canGoForward: true,
      forwardCount: 1,
    });
    expect(back.getAttribute("aria-disabled")).not.toBe("true");
    expect(forward.getAttribute("aria-disabled")).not.toBe("true");

    publishNavigationHistory({
      backCount: 0,
      canGoBack: false,
      canGoForward: false,
      forwardCount: 0,
    });
    expect(back.getAttribute("aria-disabled")).toBe("true");
    expect(forward.getAttribute("aria-disabled")).toBe("true");
  });

  it("replays Reader history with Alt+Left and Alt+Right from normal EPUB content", async () => {
    await renderReader();
    const paragraph = createRenditionTarget("p");
    publishNavigationHistory({
      backCount: 1,
      canGoBack: true,
      canGoForward: true,
      forwardCount: 1,
    });

    let backEvent!: KeyboardEvent;
    await act(async () => {
      backEvent = dispatchRenditionShortcut(paragraph, { altKey: true, key: "ArrowLeft" });
      await Promise.resolve();
    });
    expect(backEvent.defaultPrevented).toBe(true);
    expect(viewerMock.navigateBack).toHaveBeenCalledTimes(1);

    let forwardEvent!: KeyboardEvent;
    await act(async () => {
      forwardEvent = dispatchRenditionShortcut(paragraph, { altKey: true, key: "ArrowRight" });
      await Promise.resolve();
    });
    expect(forwardEvent.defaultPrevented).toBe(true);
    expect(viewerMock.navigateForward).toHaveBeenCalledTimes(1);
  });

  it("does not claim history shortcuts from editable EPUB controls", async () => {
    await renderReader();
    const input = createRenditionTarget("input");
    publishNavigationHistory({
      backCount: 1,
      canGoBack: true,
      canGoForward: true,
      forwardCount: 1,
    });

    let event!: KeyboardEvent;
    await act(async () => {
      event = dispatchRenditionShortcut(input, { altKey: true, key: "ArrowLeft" });
      await Promise.resolve();
    });

    expect(event.defaultPrevented).toBe(false);
    expect(viewerMock.navigateBack).not.toHaveBeenCalled();
  });

  it("switches progress semantics with seek readiness and owns slider Arrow keys", async () => {
    const rendered = await renderReader();
    let progress = rendered.container.querySelector<HTMLElement>("[data-reader-progress]")!;

    expect(progress.getAttribute("role")).toBe("progressbar");
    expect(progress.hasAttribute("tabindex")).toBe(false);

    publishSeekMap({ status: "unavailable" });
    progress = rendered.container.querySelector<HTMLElement>("[data-reader-progress]")!;
    expect(progress.getAttribute("role")).toBe("progressbar");

    publishSeekMap({
      resolveCfi: vi.fn(() => "epubcfi(/6/2!/4/4:0)"),
      resolveChapterLabel: vi.fn(() => "Chapter 1"),
      resolvePercentage: vi.fn(() => 0.21),
      status: "ready",
    });
    progress = rendered.container.querySelector<HTMLElement>("[data-reader-progress]")!;

    expect(progress.getAttribute("role")).toBe("slider");
    expect(progress.getAttribute("tabindex")).toBe("0");

    await act(async () => {
      progress.focus();
      progress.dispatchEvent(
        new KeyboardEvent("keydown", {
          bubbles: true,
          cancelable: true,
          key: "ArrowRight",
        }),
      );
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(viewerMock.navigateToSeekPercentage).toHaveBeenCalledWith(21);
    expect(viewerMock.next).not.toHaveBeenCalled();
  });

  it("focuses the Reader main landmark when the explicit route mounts", async () => {
    const rendered = await renderReader();
    const main = rendered.container.querySelector<HTMLElement>(`main#${MAIN_CONTENT_ID}`);

    expect(rendered.container.querySelectorAll("main")).toHaveLength(1);
    expect(main).not.toBeNull();
    expect(main?.tabIndex).toBe(-1);
    expect(document.activeElement).toBe(main);
  });

  it("replaces the whole retired Reader and recovers a rejected route without repeating teardown", async () => {
    const rendered = await renderReader();
    const navigate = vi
      .spyOn(rendered.router, "navigate")
      .mockRejectedValueOnce(new Error("Destination rejected"));
    await act(async () => {
      rendered.container
        .querySelector<HTMLButtonElement>('button[aria-label^="Back to "]')
        ?.click();
    });
    expect(viewerMock.teardown).toHaveBeenCalledOnce();
    expect(rendered.container.querySelector("#reader-toolbar")).toBeNull();
    expect(
      rendered.container.querySelector('[role="status"][aria-label="Opening book"]'),
    ).toBeNull();
    expect(
      rendered.container.querySelector("[data-reader-exit] [role=alert]")?.textContent,
    ).toContain("The destination could not be opened");
    const recovery = rendered.container.querySelector<HTMLButtonElement>(
      "[data-reader-exit] button",
    );
    expect(document.activeElement).toBe(recovery);
    expect(recovery?.disabled).toBe(false);
    await act(async () => {
      recovery?.click();
    });
    expect(rendered.router.state.location.pathname).toBe("/");
    expect(navigate).toHaveBeenCalledTimes(2);
    expect(viewerMock.teardown).toHaveBeenCalledOnce();
  });

  it.each(["smart&smartView=completed", "smart&smartView=unknown", "continue"])(
    "returns from legacy %s destinations to Library",
    async (view) => {
      const rendered = await renderReader(
        createStorage(),
        "/?archiveId=archive-books&view=" + view + "&query=space",
      );
      const back = rendered.container.querySelector<HTMLButtonElement>(
        'button[aria-label="Back to Library"]',
      );
      expect(back).toBeInstanceOf(HTMLButtonElement);
      await act(async () => {
        back?.click();
        await Promise.resolve();
      });
      expect(rendered.router.state.location.pathname).toBe("/");
      expect(viewerMock.navigateBack).not.toHaveBeenCalled();
      expect(new URLSearchParams(rendered.router.state.location.search)).toEqual(
        new URLSearchParams("archiveId=archive-books&view=library&query=space"),
      );
    },
  );

  it.each(["duplicates", "epub-issues"])(
    "preserves its %s maintenance return destination",
    async (view) => {
      const rendered = await renderReader(
        createStorage(),
        "/?archiveId=archive-books&view=" + view + "&query=space",
      );
      const back = rendered.container.querySelector<HTMLButtonElement>(
        'button[aria-label="Back to Favorites"]',
      );
      expect(back).toBeInstanceOf(HTMLButtonElement);
      await act(async () => {
        back?.click();
        await Promise.resolve();
      });
      expect(new URLSearchParams(rendered.router.state.location.search).get("view")).toBe(view);
    },
  );

  it("opens the existing book-navigation action without changing the reader route or return context", async () => {
    const rendered = await renderReader();
    const search = await openPalette();
    await act(async () => setInputValue(search, "Toggle book navigation"));
    await act(async () => {
      search.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "Enter" }));
      await Promise.resolve();
    });

    for (let attempt = 0; attempt < 10; attempt += 1) {
      if (rendered.container.querySelector("#reader-publication-navigation")) {
        break;
      }
      await act(async () => {
        await new Promise((resolve) => window.setTimeout(resolve, 0));
      });
    }

    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeInstanceOf(
      HTMLElement,
    );
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
    expect(rendered.router.state.location.state).toEqual({
      readerReturnContext: rendered.returnContext,
    });
  });

  it("registers the annotation command and opens the existing annotation surface", async () => {
    const rendered = await renderReader();
    const search = await openPalette();
    await act(async () => setInputValue(search, "Toggle annotations"));
    await act(async () => {
      search.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "Enter" }));
      await Promise.resolve();
    });

    for (let attempt = 0; attempt < 10; attempt += 1) {
      if (rendered.container.querySelector('aside[aria-label="Annotations"]')) break;
      await act(async () => {
        await new Promise((resolve) => window.setTimeout(resolve, 0));
      });
    }

    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeInstanceOf(
      HTMLElement,
    );
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
    expect(rendered.router.state.location.state).toEqual({
      readerReturnContext: rendered.returnContext,
    });
  });

  it("ignores a rendition-forwarded shortcut from an iframe text input", async () => {
    const rendered = await renderReader();
    const input = createRenditionTarget("input");
    input.type = "text";
    await act(async () => input.focus());

    let shortcutEvent!: KeyboardEvent;
    await act(async () => {
      shortcutEvent = dispatchRenditionShortcut(input);
      await Promise.resolve();
    });

    expect(shortcutEvent.defaultPrevented).toBe(false);
    expect(document.querySelector(".quick-actions")).toBeNull();
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
    expect(rendered.router.state.location.state).toEqual({
      readerReturnContext: rendered.returnContext,
    });
  });

  it("does not take the global shortcut from a publisher-owned iframe control", async () => {
    const rendered = await renderReader();
    const publisherButton = createRenditionTarget("button");
    publisherButton.textContent = "Publisher action";

    let shortcutEvent!: KeyboardEvent;
    await act(async () => {
      shortcutEvent = dispatchRenditionShortcut(publisherButton);
      await Promise.resolve();
    });

    expect(shortcutEvent.defaultPrevented).toBe(false);
    expect(document.querySelector(".quick-actions")).toBeNull();
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
  });

  it("opens from ordinary iframe content and restores focus without changing reader context", async () => {
    const rendered = await renderReader();
    const frame = getRenditionFrame();
    const paragraph = createRenditionTarget("p");
    await act(async () => frame.focus());
    expect(document.activeElement).toBe(frame);

    let shortcutEvent!: KeyboardEvent;
    await act(async () => {
      shortcutEvent = dispatchRenditionShortcut(paragraph);
    });

    const search = await openPaletteSearch();
    expect(shortcutEvent.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(search);
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
    expect(rendered.router.state.location.state).toEqual({
      readerReturnContext: rendered.returnContext,
    });

    await act(async () => {
      search.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "Escape" }));
    });

    expect(document.querySelector(".quick-actions")).toBeNull();
    expect(document.activeElement).toBe(frame);
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
    expect(rendered.router.state.location.state).toEqual({
      readerReturnContext: rendered.returnContext,
    });
  });

  it("opens Find in Book with Ctrl+F and refocuses its query when repeated", async () => {
    const rendered = await renderReader();
    const paragraph = createRenditionTarget("p");

    let shortcutEvent!: KeyboardEvent;
    await act(async () => {
      shortcutEvent = dispatchRenditionShortcut(paragraph, { ctrlKey: true, key: "f" });
    });
    expect(shortcutEvent.defaultPrevented).toBe(true);

    const input = rendered.container.querySelector<HTMLInputElement>(
      '#reader-find-in-book input[type="search"]',
    );
    expect(input).toBeInstanceOf(HTMLInputElement);
    expect(document.activeElement).toBe(input);

    const close = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Close Find in Book"]',
    )!;
    close.focus();
    await act(async () => {
      close.dispatchEvent(
        new KeyboardEvent("keydown", {
          bubbles: true,
          cancelable: true,
          ctrlKey: true,
          key: "f",
        }),
      );
    });

    expect(document.activeElement).toBe(input);
  });

  it("keeps annotation search local while Ctrl+F opens Find in Book from that field", async () => {
    const rendered = await renderReader();
    const annotationsButton = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Annotations"]',
    )!;

    await act(async () => annotationsButton.click());
    const annotationSearch = rendered.container.querySelector<HTMLInputElement>(
      'input[placeholder="Search annotations"]',
    );
    expect(annotationSearch).toBeInstanceOf(HTMLInputElement);

    await act(async () => setInputValue(annotationSearch!, "local note"));
    expect(annotationSearch?.value).toBe("local note");

    let shortcutEvent!: KeyboardEvent;
    await act(async () => {
      shortcutEvent = new KeyboardEvent("keydown", {
        bubbles: true,
        cancelable: true,
        ctrlKey: true,
        key: "f",
      });
      annotationSearch!.dispatchEvent(shortcutEvent);
    });

    expect(shortcutEvent.defaultPrevented).toBe(true);
    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeNull();
    const bookSearch = rendered.container.querySelector<HTMLInputElement>(
      '#reader-find-in-book input[type="search"]',
    );
    expect(bookSearch).toBeInstanceOf(HTMLInputElement);
    expect(document.activeElement).toBe(bookSearch);
  });

  it("opens the same Find in Book surface from the toolbar and restores trigger focus on close", async () => {
    const rendered = await renderReader();
    const searchButton = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Find in book"]',
    )!;

    await act(async () => searchButton.click());
    const input = rendered.container.querySelector<HTMLInputElement>(
      '#reader-find-in-book input[type="search"]',
    );
    expect(input).toBeInstanceOf(HTMLInputElement);
    expect(document.activeElement).toBe(input);

    const close = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Close Find in Book"]',
    )!;
    await act(async () => close.click());
    await vi.waitFor(() =>
      expect(rendered.container.querySelector("#reader-find-in-book")).toBeNull(),
    );
    await vi.waitFor(() => expect(document.activeElement).toBe(searchButton));
    expect(viewerMock.closePublicationSearch).toHaveBeenCalledTimes(1);
  });

  it("retains publication search across panel switches and retires it when the drawer closes", async () => {
    const rendered = await renderReader();
    const search = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Find in book"]',
    )!;
    const appearance = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Reader settings"]',
    )!;
    await act(async () => search.click());
    publishPublicationSearch({ ...viewerMock.publicationSearchState, query: "Retained query" });
    await act(async () => appearance.click());
    expect(viewerMock.closePublicationSearch).not.toHaveBeenCalled();
    await act(async () => search.click());
    expect(
      rendered.container.querySelector<HTMLInputElement>("#reader-find-in-book input")?.value,
    ).toBe("Retained query");
    await act(async () => appearance.click());
    await act(async () =>
      rendered.container
        .querySelector<HTMLButtonElement>('button[aria-label="Close reader settings"]')!
        .click(),
    );
    expect(viewerMock.closePublicationSearch).toHaveBeenCalledTimes(1);
  });

  it("keeps Reader controls visible after Find in Book closes and idle time passes", async () => {
    const rendered = await renderReader();
    const controls = rendered.container.querySelector<HTMLElement>("[data-reader-controls]")!;
    const searchButton = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Find in book"]',
    )!;

    vi.useFakeTimers();
    try {
      await act(async () => searchButton.click());
      expect(rendered.container.querySelector("#reader-find-in-book")).toBeInstanceOf(HTMLElement);
      expect(controls.getAttribute("data-visible")).toBe("true");

      await act(async () => vi.advanceTimersByTimeAsync(4_000));
      expect(controls.getAttribute("data-visible")).toBe("true");

      const close = rendered.container.querySelector<HTMLButtonElement>(
        'button[aria-label="Close Find in Book"]',
      )!;
      await act(async () => {
        close.click();
        vi.advanceTimersToNextFrame();
      });
      expect(rendered.container.querySelector("#reader-find-in-book")).toBeNull();
      expect(document.activeElement).toBe(searchButton);
      expect(controls.getAttribute("data-visible")).toBe("true");

      await act(async () => vi.advanceTimersByTimeAsync(4_000));
      expect(controls.getAttribute("data-visible")).toBe("true");
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(["top", "side"] as const)(
    "keeps the %s progress scrubber and active rendition stable across toolbar collapse and reveal",
    async (progressPlacement) => {
      const original = appPreferencesStore.getSnapshot();

      try {
        await act(async () => {
          await appPreferencesStore.update({
            reader: { ...original.reader, progressPlacement },
          });
        });
        const rendered = await renderReader();
        publishSeekMap({
          resolveCfi: vi.fn(() => "epubcfi(/6/2!/4/4:0)"),
          resolveChapterLabel: vi.fn(() => "Chapter 1"),
          resolvePercentage: vi.fn(() => 0.21),
          status: "ready",
        });

        const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;
        const viewer = rendered.container.querySelector<HTMLElement>(".epub-viewer")!;
        const progress = rendered.container.querySelector<HTMLElement>("[data-reader-progress]")!;
        const initialLocationPublications = viewerMock.locationPublications.mock.calls.length;

        expect(reader.getAttribute("data-toolbar-expanded")).toBe("true");
        expect(progress.getAttribute("data-placement")).toBe(progressPlacement);
        expect(progress.getAttribute("role")).toBe("slider");

        hideToolbar(rendered);

        expect(reader.getAttribute("data-toolbar-expanded")).toBeNull();
        expect(rendered.container.querySelector(".epub-viewer")).toBe(viewer);
        expect(rendered.container.querySelector("[data-reader-progress]")).toBe(progress);
        expect(viewerMock.locationPublications).toHaveBeenCalledTimes(initialLocationPublications);
        expect(viewerMock.navigateToLocation).not.toHaveBeenCalled();
        expect(viewerMock.navigateToSeekPercentage).not.toHaveBeenCalled();
        expect(viewerMock.next).not.toHaveBeenCalled();
        expect(viewerMock.previous).not.toHaveBeenCalled();
        expect(viewerMock.teardown).not.toHaveBeenCalled();

        const reveal = rendered.container.querySelector<HTMLButtonElement>(
          'button[aria-label="Show Reader toolbar"]',
        )!;
        act(() =>
          reveal.dispatchEvent(
            new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }),
          ),
        );

        expect(reader.getAttribute("data-toolbar-expanded")).toBe("true");
        expect(rendered.container.querySelector(".epub-viewer")).toBe(viewer);
        expect(rendered.container.querySelector("[data-reader-progress]")).toBe(progress);
        expect(viewerMock.locationPublications).toHaveBeenCalledTimes(initialLocationPublications);
        expect(viewerMock.navigateToLocation).not.toHaveBeenCalled();
        expect(viewerMock.navigateToSeekPercentage).not.toHaveBeenCalled();
        expect(viewerMock.next).not.toHaveBeenCalled();
        expect(viewerMock.previous).not.toHaveBeenCalled();
        expect(viewerMock.teardown).not.toHaveBeenCalled();

        hideToolbar(rendered);
        expect(reader.getAttribute("data-toolbar-expanded")).toBeNull();
        expect(rendered.container.querySelector("[data-reader-progress]")).toBe(progress);

        await act(async () => {
          progress.focus();
          progress.dispatchEvent(
            new KeyboardEvent("keydown", {
              bubbles: true,
              cancelable: true,
              key: "ArrowRight",
            }),
          );
          await Promise.resolve();
        });

        expect(viewerMock.navigateToSeekPercentage).toHaveBeenCalledTimes(1);
        expect(viewerMock.navigateToSeekPercentage).toHaveBeenCalledWith(21);
        expect(rendered.container.querySelector(".epub-viewer")).toBe(viewer);
        expect(rendered.container.querySelector("[data-reader-progress]")).toBe(progress);
      } finally {
        vi.useRealTimers();
        await act(async () => {
          await appPreferencesStore.update(original);
        });
      }
    },
  );

  it("opens a side surface from collapsed state without replacing the active rendition", async () => {
    const rendered = await renderReader();
    try {
      hideToolbar(rendered);
      const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;
      const viewer = rendered.container.querySelector<HTMLElement>(".epub-viewer")!;
      const progress = rendered.container.querySelector<HTMLElement>("[data-reader-progress]")!;
      const initialLocationPublications = viewerMock.locationPublications.mock.calls.length;

      expect(reader.getAttribute("data-toolbar-expanded")).toBeNull();

      await act(async () => {
        reader.dispatchEvent(
          new KeyboardEvent("keydown", {
            bubbles: true,
            cancelable: true,
            key: "s",
          }),
        );
      });

      expect(rendered.container.querySelector("#reader-settings")).toBeInstanceOf(HTMLElement);
      expect(reader.getAttribute("data-toolbar-expanded")).toBe("true");
      expect(rendered.container.querySelector(".epub-viewer")).toBe(viewer);
      expect(rendered.container.querySelector("[data-reader-progress]")).toBe(progress);
      expect(viewerMock.locationPublications).toHaveBeenCalledTimes(initialLocationPublications);
      expect(viewerMock.navigateToLocation).not.toHaveBeenCalled();
      expect(viewerMock.navigateToSeekPercentage).not.toHaveBeenCalled();
      expect(viewerMock.next).not.toHaveBeenCalled();
      expect(viewerMock.previous).not.toHaveBeenCalled();
      expect(viewerMock.teardown).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a manually hidden toolbar hidden through ordinary Reader activity and idle time", async () => {
    const rendered = await renderReader();
    vi.useFakeTimers();
    try {
      hideToolbar(rendered);
      const controls = rendered.container.querySelector<HTMLElement>("[data-reader-controls]")!;
      const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;
      const previousZone = rendered.container.querySelector<HTMLElement>(
        ".epub-viewer__click-zone--previous",
      )!;
      const frame = getRenditionFrame();

      expect(controls.getAttribute("data-visible")).toBeNull();
      expect(controls.hasAttribute("inert")).toBe(true);

      act(() => {
        reader.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
        previousZone.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
        frame.contentDocument!.body.dispatchEvent(
          new PointerEvent("pointermove", { bubbles: true }),
        );
        frame.contentDocument!.body.dispatchEvent(new TouchEvent("touchmove", { bubbles: true }));
      });
      await act(async () => vi.advanceTimersByTimeAsync(4_000));

      expect(controls.getAttribute("data-visible")).toBeNull();
      expect(
        rendered.container.querySelector('button[aria-label="Show Reader toolbar"]'),
      ).toBeInstanceOf(HTMLButtonElement);
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    [
      "Find in Book",
      { ctrlKey: true, key: "f" },
      "#reader-find-in-book",
      'button[aria-label="Close Find in Book"]',
      'button[aria-label="Find in book"]',
    ],
    [
      "Book navigation",
      { key: "t" },
      "#reader-publication-navigation",
      'button[aria-label="Close book navigation"]',
      'button[aria-label="Book navigation"]',
    ],
    [
      "Annotations",
      { key: "a" },
      'aside[aria-label="Annotations"]',
      'button[aria-label="Close annotations"]',
      'button[aria-label="Annotations"]',
    ],
    [
      "Reader settings",
      { key: "s" },
      "#reader-settings",
      'button[aria-label="Close reader settings"]',
      'button[aria-label="Reader settings"]',
    ],
  ])(
    "keeps the toolbar expanded while the %s shortcut-owned surface is open",
    async (_label, shortcut, surfaceSelector, closeSelector, triggerSelector) => {
      const rendered = await renderReader();
      vi.useFakeTimers();
      try {
        hideToolbar(rendered);
        const controls = rendered.container.querySelector<HTMLElement>("[data-reader-controls]")!;
        const reader = rendered.container.querySelector<HTMLElement>(".reader-page")!;

        await act(async () => {
          reader.dispatchEvent(
            new KeyboardEvent("keydown", {
              bubbles: true,
              cancelable: true,
              ...shortcut,
            }),
          );
        });
        expect(rendered.container.querySelector(surfaceSelector)).toBeInstanceOf(HTMLElement);
        expect(controls.getAttribute("data-visible")).toBe("true");

        await act(async () => vi.advanceTimersByTimeAsync(3_000));
        expect(controls.getAttribute("data-visible")).toBe("true");

        const close = rendered.container.querySelector<HTMLButtonElement>(closeSelector)!;
        const trigger = rendered.container.querySelector<HTMLButtonElement>(triggerSelector)!;
        await act(async () => {
          close.click();
          vi.advanceTimersToNextFrame();
        });
        expect(rendered.container.querySelector(surfaceSelector)).toBeNull();
        expect(document.activeElement).toBe(trigger);
        expect(controls.getAttribute("data-visible")).toBe("true");

        act(() => reader.focus());
        await act(async () => vi.advanceTimersByTimeAsync(4_000));
        expect(controls.getAttribute("data-visible")).toBe("true");
      } finally {
        vi.useRealTimers();
      }
    },
  );

  it("routes Find in Book result activation through the publication search controller", async () => {
    const rendered = await renderReader();
    const searchButton = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Find in book"]',
    )!;
    await act(async () => searchButton.click());

    const result = Object.freeze({
      chapterId: "chapter-1",
      chapterLabel: "Chapter 1",
      excerpt: "A searchable phrase in context",
      excerptMatch: Object.freeze({ end: 19, start: 2 }),
      id: "search-result-1",
      matchedText: "searchable phrase",
      position: Object.freeze({ matchIndex: 0, spineIndex: 0 }),
      target: "epubcfi(/6/2!/4/2:3)",
    });
    publishPublicationSearch({
      error: null,
      query: "searchable phrase",
      requestRevision: 2,
      results: Object.freeze([result]),
      selectedResult: result,
      status: "ready",
      truncated: false,
    });

    const resultButton = rendered.container.querySelector<HTMLButtonElement>(
      "[data-reader-search-result] > button",
    );
    expect(resultButton?.textContent).toContain("A searchable phrase in context");

    await act(async () => resultButton?.click());
    expect(viewerMock.navigateToPublicationSearchResult).toHaveBeenCalledWith("search-result-1");
  });

  it("executes configurable reader commands directly in the parent document", async () => {
    const rendered = await renderReader();
    const target = rendered.container.querySelector<HTMLElement>(".reader-page")!;

    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "t" }),
      );
    });
    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeInstanceOf(
      HTMLElement,
    );

    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "s" }),
      );
    });
    expect(rendered.container.querySelector("#reader-settings")).toBeInstanceOf(HTMLElement);
    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeNull();
  });

  it("executes configurable reader commands from ordinary EPUB content", async () => {
    const rendered = await renderReader();
    const paragraph = createRenditionTarget("p");

    let event!: KeyboardEvent;
    await act(async () => {
      event = dispatchRenditionShortcut(paragraph, { key: "a" });
    });

    expect(event.defaultPrevented).toBe(true);
    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeInstanceOf(
      HTMLElement,
    );
  });

  it("updates the bookmark control quietly for direct add and remove shortcuts", async () => {
    const storage = createStorage();
    const createdBookmark = {
      bookId: "book",
      cfiRange: "epubcfi(/6/4)",
      chapterHref: "chapter-1",
      createdAt: "2026-07-20T00:00:00.000Z",
      id: "bookmark-direct",
      type: "bookmark" as const,
      updatedAt: "2026-07-20T00:00:00.000Z",
    };
    const createBookmark = storage.createAnnotation as (
      bookId: string,
      input: CreateBookmarkAnnotationInput,
    ) => Promise<BookmarkAnnotation>;
    vi.mocked(createBookmark).mockResolvedValue(createdBookmark);
    vi.mocked(storage.deleteAnnotation).mockResolvedValue(true);
    const rendered = await renderReader(storage);
    const target = rendered.container.querySelector<HTMLElement>(".reader-page")!;

    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "b" }),
      );
      await Promise.resolve();
    });

    expect(storage.createAnnotation).toHaveBeenCalledWith("book", {
      chapterHref: "chapter-1",
      cfiRange: "epubcfi(/6/4)",
      label: "Chapter 1",
      type: "bookmark",
    });
    const removeBookmark = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Bookmark"]',
    );
    expect(removeBookmark?.getAttribute("aria-pressed")).toBe("true");
    expect(rendered.container.querySelector("[data-reader-annotation-feedback]")).toBeNull();

    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "b" }),
      );
      await Promise.resolve();
    });

    expect(storage.deleteAnnotation).toHaveBeenCalledWith("book", createdBookmark.id);
    const addBookmark = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Bookmark"]',
    );
    expect(addBookmark).toBe(removeBookmark);
    expect(addBookmark?.getAttribute("aria-pressed")).toBe("false");
    expect(rendered.container.querySelector("[data-reader-annotation-feedback]")).toBeNull();
    expect(
      Array.from(rendered.container.querySelectorAll("button")).some(
        (candidate) => candidate.textContent === "Undo",
      ),
    ).toBe(false);
  });

  it("keeps bookmark failure feedback visible and dismissible without changing toolbar state", async () => {
    const storage = createStorage();
    vi.mocked(storage.createAnnotation).mockRejectedValue(new Error("disk unavailable"));
    const rendered = await renderReader(storage);
    const target = rendered.container.querySelector<HTMLElement>(".reader-page")!;

    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "b" }),
      );
      await Promise.resolve();
    });

    const addBookmark = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Bookmark"]',
    );
    expect(addBookmark?.getAttribute("aria-pressed")).toBe("false");
    const feedback = rendered.container.querySelector<HTMLElement>(
      "[data-reader-annotation-feedback]",
    );
    expect(feedback?.getAttribute("role")).toBe("alert");
    expect(feedback?.textContent).toContain("Bookmark could not be added.");

    await act(async () => {
      rendered.container
        .querySelector<HTMLButtonElement>('button[aria-label="Dismiss annotation message"]')
        ?.click();
    });
    expect(rendered.container.querySelector("[data-reader-annotation-feedback]")).toBeNull();
  });

  it("applies reader remapping, clearing, reset, and active shortcut attributes immediately", async () => {
    await appPreferencesStore.update({
      keyboard: {
        shortcuts: {
          "reader.open-toc": {
            binding: { alt: false, key: "q", primary: false, shift: false },
          },
        },
      },
    });
    const rendered = await renderReader();
    const target = rendered.container.querySelector<HTMLElement>(".reader-page")!;
    const tocButton = () =>
      rendered.container.querySelector<HTMLButtonElement>('button[aria-label="Book navigation"]')!;

    expect(tocButton().getAttribute("aria-keyshortcuts")).toBe("Q");
    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "t" }),
      );
    });
    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeNull();
    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "q" }),
      );
    });
    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeInstanceOf(
      HTMLElement,
    );

    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "q" }),
      );
      await appPreferencesStore.update({
        keyboard: { shortcuts: { "reader.open-toc": { disabled: true } } },
      });
    });
    expect(tocButton().hasAttribute("aria-keyshortcuts")).toBe(false);
    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "q" }),
      );
    });
    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeNull();

    await act(async () => {
      await appPreferencesStore.update({ keyboard: { shortcuts: {} } });
    });
    expect(tocButton().getAttribute("aria-keyshortcuts")).toBe("T");
    await act(async () => {
      target.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "t" }),
      );
    });
    expect(rendered.container.querySelector("#reader-publication-navigation")).toBeInstanceOf(
      HTMLElement,
    );
  });

  it("blocks EPUB reader commands while the parent Quick Actions dialog is open", async () => {
    const rendered = await renderReader();
    const paragraph = createRenditionTarget("p");
    await openPalette();

    let event!: KeyboardEvent;
    await act(async () => {
      event = dispatchRenditionShortcut(paragraph, { key: "a" });
    });

    expect(event.defaultPrevented).toBe(false);
    expect(document.querySelector(".quick-actions")).not.toBeNull();
    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeNull();
  });

  it("closes the palette on Escape before the reader handles its own Back action", async () => {
    const rendered = await renderReader();
    const search = await openPalette();

    await act(async () => {
      search.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "Escape" }));
    });

    expect(document.querySelector(".quick-actions")).toBeNull();
    expect(rendered.router.state.location.pathname).toBe("/reader/book");
    expect(rendered.router.state.location.state).toEqual({
      readerReturnContext: rendered.returnContext,
    });
  });

  it("marks an annotation current only after start-CFI navigation succeeds", async () => {
    const highlight: HighlightAnnotation = {
      cfiRange: "epubcfi(/6/2!/4/2,/1:10,/1:30)",
      chapterHref: "chapter-1",
      color: "yellow",
      createdAt: "2026-07-13T00:00:00.000Z",
      id: "highlight-navigation",
      selectedText: "Boundary passage",
      type: "highlight",
      updatedAt: "2026-07-13T00:00:00.000Z",
    };
    const storage = createStorage();
    vi.mocked(storage.listAnnotations).mockResolvedValue([highlight]);
    let settleNavigation!: (opened: boolean) => void;
    const pendingNavigation = new Promise<boolean>((resolve) => {
      settleNavigation = resolve;
    });
    viewerMock.navigateToLocation
      .mockResolvedValueOnce(false)
      .mockReturnValueOnce(pendingNavigation);
    const rendered = await renderReader(storage);
    const openAnnotations = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Annotations"]',
    )!;

    await act(async () => openAnnotations.click());
    await vi.waitFor(() =>
      expect(rendered.container.querySelector('[aria-label="Go to Highlight"]')).toBeInstanceOf(
        HTMLElement,
      ),
    );
    const firstTarget = rendered.container.querySelector<HTMLButtonElement>(
      '[aria-label="Go to Highlight"]',
    )!;
    await act(async () => firstTarget.click());
    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeInstanceOf(
      HTMLElement,
    );
    expect(firstTarget.getAttribute("aria-current")).toBeNull();

    act(() => firstTarget.click());
    expect(firstTarget.getAttribute("aria-current")).toBeNull();
    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeInstanceOf(
      HTMLElement,
    );
    await act(async () => {
      settleNavigation(true);
      await pendingNavigation;
    });
    expect(rendered.container.querySelector('aside[aria-label="Annotations"]')).toBeNull();
    const navigationTarget = viewerMock.navigateToLocation.mock.calls[1]?.[0] as string;
    expect(navigationTarget).not.toBe(highlight.cfiRange);
    expect(navigationTarget).toContain(":10");
    expect(navigationTarget).not.toContain(",");

    await act(async () => openAnnotations.click());
    await vi.waitFor(() =>
      expect(
        rendered.container
          .querySelector('[aria-label="Go to Highlight"]')
          ?.getAttribute("aria-current"),
      ).toBe("location"),
    );
  });
});
