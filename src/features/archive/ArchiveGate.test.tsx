// @vitest-environment happy-dom

import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ArchiveState } from "../../stores/archiveStore";
import type { LibrarySnapshot } from "../../storage/LibraryStorage";
import { ArchiveGate } from "./ArchiveGate";
import { useArchive } from "./useArchive";

const routerMock = vi.hoisted(() => ({
  navigate: vi.fn(),
  subscribe: vi.fn(() => () => undefined),
  state: { location: { pathname: "/reader/shared-book" } },
}));
const storageMock = vi.hoisted(() => ({
  rescan: vi.fn(async () => undefined),
  reset: vi.fn(),
  getLibrarySnapshot: vi.fn(),
  observeLibrarySnapshot: vi.fn(() => () => undefined),
}));

let archiveState: ArchiveState;
let scanOnStartup = false;

vi.mock("../../app/router", () => ({ router: routerMock }));
vi.mock("../../storage/useLibraryStorage", () => ({ useLibraryStorage: () => storageMock }));
vi.mock("../../stores/appPreferencesStore", () => ({
  useFilesAndMetadataPreferences: () => ({ liveWatcherEnabled: false, scanOnStartup }),
}));
vi.mock("../../stores/archiveStore", () => ({
  archiveStore: {
    getSnapshot: () => archiveState,
    subscribe: () => () => undefined,
    registerTransitionGuard: () => () => undefined,
    setWatcherError: vi.fn(),
    refreshActiveArchive: vi.fn(),
    openArchiveManagerWindow: vi.fn(),
  },
}));

function readyArchive(id: string): ArchiveState {
  return {
    archive: {
      createdAt: "2026-07-14T00:00:00.000Z",
      displayName: id,
      id,
      lastOpenedAt: "2026-07-14T00:00:00.000Z",
      rootPath: `D:\\${id}`,
    },
    archives: [],
    error: null,
    path: `D:\\${id}`,
    status: "ready",
    watcherError: null,
  };
}

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

let root: Root | null = null;
let container: HTMLDivElement | null = null;

async function render(
  children: ReactNode = <div data-testid="reader">Reader</div>,
  preparedArchiveAtMount?: { id: string; rootPath: string },
  snapshot?: Partial<LibrarySnapshot>,
) {
  storageMock.getLibrarySnapshot.mockReturnValue({
    archiveRootPath: archiveState.path,
    hasData: true,
    loadState: "ready",
    ...snapshot,
  } as LibrarySnapshot);
  container ??= document.body.appendChild(document.createElement("div"));
  root ??= createRoot(container);
  await act(async () =>
    root?.render(
      <ArchiveGate preparedArchiveAtMount={preparedArchiveAtMount}>{children}</ArchiveGate>,
    ),
  );
  return container;
}

afterEach(() => {
  if (root) act(() => root?.unmount());
  container?.remove();
  root = null;
  container = null;
  routerMock.navigate.mockReset();
  routerMock.state.location.pathname = "/reader/shared-book";
  scanOnStartup = false;
  storageMock.reset.mockReset();
  storageMock.rescan.mockReset();
});

describe("ArchiveGate ready archive replacement", () => {
  it("does not publish a destination when navigate resolves before the guarded route commits", async () => {
    let routeChanged = () => {};
    routerMock.subscribe.mockImplementationOnce((listener?: () => void) => {
      routeChanged = listener ?? (() => {});
      return () => undefined;
    });
    function Workspace() {
      const archive = useArchive();
      return <aside>{archive.status === "ready" ? archive.archive.id : "no archive"}</aside>;
    }
    archiveState = readyArchive("archive-a");
    const rendered = await render(<Workspace />);
    routerMock.navigate.mockResolvedValueOnce(undefined);
    archiveState = readyArchive("archive-b");
    await render(<Workspace />);
    expect(rendered.querySelector("aside")?.textContent).toBe("archive-a");
    expect(rendered.querySelector("[data-archive-blocked]")).not.toBeNull();
    await act(async () => {
      routerMock.state.location.pathname = "/";
      routeChanged();
    });
    expect(rendered.querySelector("aside")?.textContent).toBe("archive-b");
    expect(rendered.querySelector("[data-archive-blocked]")).toBeNull();
  });
  it("publishes the new identity only with a consistent ready snapshot", async () => {
    function Workspace() {
      const archive = useArchive();
      return <aside>{archive.status === "ready" ? archive.archive.id : "no archive"}</aside>;
    }
    routerMock.state.location.pathname = "/";
    archiveState = readyArchive("archive-a");
    const rendered = await render(<Workspace />);
    const chrome = rendered.querySelector("aside");
    archiveState = readyArchive("archive-b");
    await render(<Workspace />, undefined, { loadState: "loading" });
    expect(chrome?.textContent).toBe("archive-a");
    expect(rendered.querySelector("[data-archive-blocked]")).not.toBeNull();
    await render(<Workspace />, undefined, { loadState: "error" });
    expect(chrome?.textContent).toBe("archive-a");
    expect(rendered.querySelector('[role="alert"]')?.textContent).toContain("Try again");
    await render(<Workspace />);
    expect(chrome?.textContent).toBe("archive-b");
    expect(rendered.querySelector("[data-archive-blocked]")).toBeNull();
  });

  it("ignores an older route completion after another archive supersedes it", async () => {
    function Workspace() {
      const archive = useArchive();
      return <aside>{archive.status === "ready" ? archive.archive.id : "no archive"}</aside>;
    }
    archiveState = readyArchive("archive-a");
    const rendered = await render(<Workspace />);
    const b = deferred();
    const c = deferred();
    routerMock.navigate.mockReturnValueOnce(b.promise).mockReturnValueOnce(c.promise);
    archiveState = readyArchive("archive-b");
    await render(<Workspace />);
    archiveState = readyArchive("archive-c");
    await render(<Workspace />);
    await act(async () => b.resolve());
    expect(rendered.querySelector("aside")?.textContent).toBe("archive-a");
    await act(async () => {
      routerMock.state.location.pathname = "/";
      c.resolve();
    });
    expect(rendered.querySelector("aside")?.textContent).toBe("archive-c");
    expect(routerMock.navigate).toHaveBeenCalledTimes(2);
  });

  it("does not reset storage that main startup already prepared", async () => {
    archiveState = readyArchive("archive-a");
    await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });

    expect(storageMock.reset).not.toHaveBeenCalled();

    archiveState = readyArchive("archive-b");
    routerMock.state.location.pathname = "/";
    await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });
    await act(async () => Promise.resolve());

    expect(storageMock.reset).toHaveBeenCalledTimes(1);
    expect(storageMock.reset).toHaveBeenCalledWith("D:\\archive-b");
  });

  it("keeps a same-archive refresh mounted without another reset or startup scan", async () => {
    scanOnStartup = true;
    archiveState = readyArchive("archive-a");
    const rendered = await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });

    expect(storageMock.reset).not.toHaveBeenCalled();
    expect(storageMock.rescan).toHaveBeenCalledTimes(1);

    archiveState = readyArchive("archive-a");
    await render(undefined, { id: "archive-b", rootPath: "D:\\archive-b" });
    await act(async () => Promise.resolve());

    expect(storageMock.reset).not.toHaveBeenCalled();
    expect(storageMock.rescan).toHaveBeenCalledTimes(1);
    expect(rendered.querySelector('[data-testid="reader"]')).toBeInstanceOf(HTMLElement);
  });

  it("owns one reset for each repeated ready archive transition", async () => {
    archiveState = readyArchive("archive-a");
    await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });

    archiveState = readyArchive("archive-b");
    routerMock.state.location.pathname = "/";
    await render(undefined, { id: "archive-c", rootPath: "D:\\archive-c" });
    await act(async () => Promise.resolve());

    archiveState = readyArchive("archive-c");
    await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });
    await act(async () => Promise.resolve());

    expect(storageMock.reset.mock.calls).toEqual([["D:\\archive-b"], ["D:\\archive-c"]]);
  });

  it("resets a changed archive before starting its scan", async () => {
    scanOnStartup = true;
    archiveState = readyArchive("archive-a");
    await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });

    archiveState = readyArchive("archive-b");
    routerMock.state.location.pathname = "/";
    await render(undefined, { id: "archive-a", rootPath: "D:\\archive-a" });
    await act(async () => Promise.resolve());

    expect(storageMock.reset).toHaveBeenCalledTimes(1);
    expect(storageMock.rescan).toHaveBeenCalledTimes(2);
    expect(storageMock.reset.mock.invocationCallOrder[0]).toBeLessThan(
      storageMock.rescan.mock.invocationCallOrder[1]!,
    );
  });

  it("keeps archive replacement isolated from global appearance", async () => {
    archiveState = readyArchive("archive-a");
    await render();
    expect(storageMock.reset).toHaveBeenCalledWith("D:\\archive-a");

    archiveState = readyArchive("archive-b");
    routerMock.state.location.pathname = "/";
    await render();
    await act(async () => Promise.resolve());

    expect(storageMock.reset).toHaveBeenLastCalledWith("D:\\archive-b");
  });

  it("keeps the outgoing frame inert until the new archive Library route commits", async () => {
    archiveState = readyArchive("archive-a");
    const rendered = await render();
    expect(rendered.querySelector('[data-testid="reader"]')).toBeInstanceOf(HTMLElement);

    const navigation = deferred();
    routerMock.navigate.mockImplementation(() => navigation.promise);
    archiveState = readyArchive("archive-b");
    await render();

    expect(rendered.querySelector('[data-testid="reader"]')).toBeInstanceOf(HTMLElement);
    expect(rendered.querySelector("[data-archive-workspace]")?.hasAttribute("inert")).toBe(true);
    expect(rendered.querySelector('[role="status"][aria-label="Opening archive"]')).not.toBeNull();
    expect(routerMock.navigate).toHaveBeenCalledWith(
      {
        pathname: "/",
        search: "archiveId=archive-b&view=library",
      },
      { replace: true },
    );

    await act(async () => {
      routerMock.state.location.pathname = "/";
      navigation.resolve();
      await navigation.promise;
    });
    expect(rendered.querySelector('[data-testid="reader"]')).toBeInstanceOf(HTMLElement);
  });

  it("retains the presented identity and chrome during loading and recoverable failure", async () => {
    function Workspace() {
      const archive = useArchive();
      return <aside>{archive.status === "ready" ? archive.archive.id : "no archive"}</aside>;
    }
    archiveState = readyArchive("archive-a");
    const rendered = await render(<Workspace />);
    const chrome = rendered.querySelector("aside");
    archiveState = { status: "loading", path: null, error: null, archives: [] };
    await render(<Workspace />);
    expect(rendered.querySelector("aside")).toBe(chrome);
    expect(chrome?.textContent).toBe("archive-a");
    expect(storageMock.reset).toHaveBeenCalledTimes(1);
    archiveState = { status: "error", path: "D:\\archive-b", error: "unavailable", archives: [] };
    await render(<Workspace />);
    expect(rendered.querySelector("aside")).toBe(chrome);
    expect(rendered.querySelector('[role="alert"]')?.textContent).toContain("Try again");
  });

  it("does not issue another navigation when the archive switch already reached Library", async () => {
    archiveState = readyArchive("archive-a");
    await render();
    routerMock.state.location.pathname = "/";
    archiveState = readyArchive("archive-b");
    await render();
    await act(async () => Promise.resolve());

    expect(routerMock.navigate).not.toHaveBeenCalled();
    expect(container?.querySelector('[data-testid="reader"]')).toBeInstanceOf(HTMLElement);
  });
});
