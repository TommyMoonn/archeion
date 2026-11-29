// @vitest-environment happy-dom

import { activateSelectOption } from "../../test/activateSelectOption";
import { act } from "react";
import { describe, expect, it, vi } from "vitest";

import { archiveStore, type ArchiveState } from "../../stores/archiveStore";
import { appPreferencesStore } from "../../stores/appPreferencesStore";
import type { Book } from "../../types/book";
import type { Folder } from "../../types/folder";
import { createDefaultLibraryFilters } from "../../types/library";
import { MAIN_CONTENT_ID } from "../../components/SkipLink";
import {
  createBooksLoadController,
  createStorage,
  readyState,
  renderLibraryPage,
  selectionBook,
  setInputValue,
  setupLibraryPageTestSuite,
  waitForButtonWithLabel,
  waitForButtonWithText,
  waitForSeriesOverview,
} from "./LibraryPage.testUtils";

describe("LibraryPage navigation and archive loading", () => {
  const suite = setupLibraryPageTestSuite();

  it("shares Recently added across Library, Favorites and Folder books", async () => {
    const folder = {
      id: "folder-fiction",
      name: "Fiction",
      relativePath: "Fiction",
      createdAt: "2026-07-01",
      updatedAt: "2026-07-01",
    } satisfies Folder;
    const books = [
      { ...selectionBook("alpha", "Alpha", folder.id), isFavorite: true, addedAt: "2026-07-01" },
      { ...selectionBook("beta", "Beta", folder.id), isFavorite: true, addedAt: "2026-07-02" },
      { ...selectionBook("gamma", "Gamma"), addedAt: "2026-07-03" },
    ];
    const { container, root } = await renderLibraryPage(
      createStorage({ books, folders: [folder] }),
    );
    suite.trackRoot(root);
    const visibleIds = () =>
      Array.from(container.querySelectorAll("[data-reader-book-id]"), (book) =>
        book.getAttribute("data-reader-book-id"),
      );
    const sort = () => waitForButtonWithLabel(container, "Sort library");

    expect(visibleIds()).toEqual(["alpha", "beta", "gamma"]);
    const sortTrigger = await sort();
    await act(async () => sortTrigger.click());
    const option = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]')).find(
      (item) => item.textContent === "Recently added",
    )!;
    await act(async () => activateSelectOption(option));
    expect(visibleIds()).toEqual(["gamma", "beta", "alpha"]);
    expect(appPreferencesStore.getBooksCollectionSnapshot().sortBy).toBe("recently-added");

    const favorites = await waitForButtonWithLabel(container, "Favorites");
    await act(async () => favorites.click());
    expect((await sort()).textContent).toContain("Recently added");
    expect(visibleIds()).toEqual(["beta", "alpha"]);

    const folderTree = container.querySelector<HTMLElement>('[aria-label="Library folders"]');
    if (!folderTree) throw new Error("The folder tree was not rendered.");
    const fiction = await waitForButtonWithText(folderTree, "Fiction");
    await act(async () => fiction.click());
    expect(container.querySelector(".library-header h1")?.textContent).toBe("Fiction");
    expect((await sort()).textContent).toContain("Recently added");
    expect(visibleIds()).toEqual(["beta", "alpha"]);

    const library = await waitForButtonWithLabel(container, "Library");
    await act(async () => library.click());
    expect((await sort()).textContent).toContain("Recently added");
    expect(visibleIds()).toEqual(["gamma", "beta", "alpha"]);
  });

  it("keeps Recently added List view usable for missing and malformed legacy dates", async () => {
    await appPreferencesStore.updateLibraryCollection("books", {
      sortBy: "recently-added",
      viewMode: "list",
    });
    const validDate = "2026-07-03T12:30Z";
    const books = [
      { ...selectionBook("malformed", "Alpha"), addedAt: "not a date" },
      { ...selectionBook("missing", "Beta"), addedAt: undefined },
      { ...selectionBook("dated", "Zeta"), addedAt: validDate },
    ];
    const { container, root } = await renderLibraryPage(createStorage({ books }));
    suite.trackRoot(root);
    const rows = Array.from(container.querySelectorAll(".book-row"), (row) => ({
      id: row.getAttribute("data-reader-book-id"),
      date: row.querySelector(".book-row__date")?.textContent,
    }));

    const formattedDate = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" }).format(
      new Date(validDate),
    );
    expect(rows).toEqual([
      { id: "dated", date: formattedDate },
      { id: "malformed", date: "—" },
      { id: "missing", date: "—" },
    ]);
  });

  it("keeps the session-local sidebar state across Library-owned routes", async () => {
    const session = await renderLibraryPage(createStorage());
    suite.trackRoot(session.root);

    await act(async () => {
      document.querySelector<HTMLButtonElement>('button[aria-label="Collapse sidebar"]')?.click();
    });

    expect(
      session.container.querySelector(".app-shell")?.getAttribute("data-sidebar-collapsed"),
    ).toBe("true");

    await act(async () => {
      session.container.querySelector<HTMLButtonElement>('button[aria-label="Folders"]')?.click();
    });

    expect(
      session.container
        .querySelector<HTMLButtonElement>('button[aria-label="Folders"]')
        ?.getAttribute("aria-current"),
    ).toBe("page");
    expect(
      session.container.querySelector(".app-shell")?.getAttribute("data-sidebar-collapsed"),
    ).toBe("true");
    expect(
      document.querySelector<HTMLButtonElement>('button[aria-label="Expand sidebar"]'),
    ).not.toBeNull();
  });

  it("enters main content for explicit navigation without moving focus on background refresh", async () => {
    const loadController = createBooksLoadController();
    const storage = createStorage({
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(storage);
    suite.trackRoot(session.root);
    const search = session.container.querySelector<HTMLInputElement>(
      'input[name="archeion-library-search"]',
    );
    const main = session.container.querySelector<HTMLElement>(`main#${MAIN_CONTENT_ID}`);

    expect(session.container.querySelectorAll("main")).toHaveLength(1);
    act(() => search?.focus());
    expect(document.activeElement).toBe(search);

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([]);
      loadController.finishLoading();
      await Promise.resolve();
    });

    expect(document.activeElement).toBe(search);

    await act(async () => {
      session.container.querySelector<HTMLButtonElement>('button[aria-label="Folders"]')?.click();
    });

    expect(document.activeElement).toBe(main);
    expect(main?.querySelector("h1")?.textContent).toBe("Folders");
  });

  it("preserves the selected folder and search query when filters change", async () => {
    const folder: Folder = {
      id: "folder-fiction",
      name: "Fiction",
      parentId: null,
      relativePath: "Fiction",
      parentPath: null,
      createdAt: "1",
      updatedAt: "1",
    };
    const book: Book = {
      addedAt: "1",
      fileName: "Dune.epub",
      folderId: folder.id,
      id: "book-dune",
      isFavorite: false,
      originalTitle: "Dune",
      relativePath: "Fiction/Dune.epub",
      progressPercent: 68,
      sourceMetadata: {
        title: "Dune",
        creator: "Frank Herbert",
        series: "Dune",
      },
      updatedAt: "1",
    };
    const storage = createStorage({ books: [book], folders: [folder] });
    const session = await renderLibraryPage(
      storage,
      "/?view=folder&folderPath=Fiction&archiveId=archive-books",
    );
    suite.trackRoot(session.root);

    const search = session.container.querySelector<HTMLInputElement>(
      'input[name="archeion-library-search"]',
    );
    expect(search).not.toBeNull();

    await act(async () => {
      if (search) setInputValue(search, "Dune");
    });

    await act(async () =>
      (await waitForButtonWithLabel(session.container, "Filter library")).click(),
    );
    const seriesSelect = session.container.querySelector<HTMLButtonElement>(
      'button[role="combobox"][aria-label="Add series filter"]',
    );
    expect(seriesSelect).not.toBeNull();

    await act(async () => {
      seriesSelect?.click();
      await Promise.resolve();
    });

    const seriesOption = Array.from(
      session.container.querySelectorAll<HTMLElement>('[role="option"]'),
    ).find((option) => option.textContent?.trim() === "Dune");

    await act(async () => {
      if (seriesOption) activateSelectOption(seriesOption);
      await Promise.resolve();
    });

    expect(session.container.querySelector(".library-header h1")?.textContent).toBe("Fiction");
    expect(
      session.container.querySelector(".book-cover > .book-card__progress-badge")?.textContent,
    ).toBe("68%");
    expect(search?.value).toBe("Dune");
    expect(appPreferencesStore.getSnapshot().library.filters.series).toEqual(["Dune"]);
  });

  it("prunes stale archive metadata filters only after books load without changing folder or search state", async () => {
    const folder: Folder = {
      id: "folder-fiction",
      name: "Fiction",
      parentId: null,
      relativePath: "Fiction",
      parentPath: null,
      createdAt: "1",
      updatedAt: "1",
    };
    const book: Book = {
      addedAt: "1",
      coverPath: "cover.jpg",
      fileName: "Dune.epub",
      folderId: folder.id,
      id: "book-dune",
      isFavorite: true,
      originalTitle: "Dune",
      progressPercent: 45,
      relativePath: "Fiction/Dune.epub",
      sourceMetadata: {
        title: "Dune",
        creator: "Frank Herbert",
        series: "Shared Series",
        subjects: ["Shared Subject"],
        language: "en",
        publisher: "Shared Press",
      },
      updatedAt: "1",
    };
    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        filters: {
          ...createDefaultLibraryFilters(),
          series: ["Shared Series", "Old Series"],
          subjects: ["Shared Subject", "Old Subject"],
          languages: ["EN", "fr"],
          publishers: ["Shared Press", "Old Press"],
          readingStatuses: ["in-progress"],
          favoritesOnly: true,
          missingMetadata: true,
          missingCover: true,
        },
      },
    });
    const updatePreferences = vi.spyOn(appPreferencesStore, "update");
    const loadController = createBooksLoadController([folder]);
    const storage = createStorage({
      folders: [folder],
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(
      storage,
      "/?view=folder&folderPath=Fiction&archiveId=archive-books",
    );
    suite.trackRoot(session.root);
    const search = session.container.querySelector<HTMLInputElement>(
      'input[name="archeion-library-search"]',
    );

    await act(async () => {
      if (search) setInputValue(search, "Dune");
    });

    expect(updatePreferences).not.toHaveBeenCalled();
    expect(appPreferencesStore.getSnapshot().library.filters.series).toEqual([
      "Shared Series",
      "Old Series",
    ]);

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([book]);
      loadController.finishLoading();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(appPreferencesStore.getSnapshot().library.filters).toEqual({
      ...createDefaultLibraryFilters(),
      series: ["Shared Series"],
      subjects: ["Shared Subject"],
      languages: ["EN"],
      publishers: ["Shared Press"],
      readingStatuses: ["in-progress"],
      favoritesOnly: true,
      missingMetadata: true,
      missingCover: true,
    });
    expect(updatePreferences).toHaveBeenCalledTimes(1);
    expect(session.container.querySelector(".library-header h1")?.textContent).toBe("Fiction");
    expect(search?.value).toBe("Dune");
  });

  it("does not rewrite preferences when all selected archive metadata remains available", async () => {
    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        filters: {
          ...createDefaultLibraryFilters(),
          series: ["Shared Series"],
          subjects: ["Shared Subject"],
          languages: ["EN"],
          publishers: ["Shared Press"],
          readingStatuses: ["unread"],
          favoritesOnly: true,
        },
      },
    });
    const updatePreferences = vi.spyOn(appPreferencesStore, "update");
    const loadController = createBooksLoadController();
    const storage = createStorage({
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(storage);
    suite.trackRoot(session.root);

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([
        {
          addedAt: "1",
          fileName: "Book.epub",
          id: "book",
          isFavorite: true,
          originalTitle: "Book",
          progressPercent: 0,
          sourceMetadata: {
            title: "Book",
            creator: "Author",
            series: "shared series",
            subjects: ["shared subject"],
            language: "en",
            publisher: "shared press",
          },
          updatedAt: "1",
        },
      ]);
      loadController.finishLoading();
      await Promise.resolve();
    });

    expect(updatePreferences).not.toHaveBeenCalled();
  });

  it("clears stale archive metadata filters after an empty archive finishes loading", async () => {
    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        filters: {
          ...createDefaultLibraryFilters(),
          series: ["Old Series"],
          subjects: ["Old Subject"],
          languages: ["fr"],
          publishers: ["Old Press"],
          readingStatuses: ["completed"],
          favoritesOnly: true,
          missingMetadata: true,
          missingCover: true,
        },
      },
    });
    const updatePreferences = vi.spyOn(appPreferencesStore, "update");
    const loadController = createBooksLoadController();
    const storage = createStorage({
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(storage);
    suite.trackRoot(session.root);

    expect(appPreferencesStore.getSnapshot().library.filters.series).toEqual(["Old Series"]);

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([]);
      loadController.finishLoading();
      await Promise.resolve();
      await Promise.resolve();
    });

    await act(async () => {
      await Promise.resolve();
    });

    expect(appPreferencesStore.getSnapshot().library.filters).toEqual({
      ...createDefaultLibraryFilters(),
      readingStatuses: ["completed"],
      favoritesOnly: true,
      missingMetadata: true,
      missingCover: true,
    });
    expect(updatePreferences).toHaveBeenCalledTimes(1);
  });

  it("preserves archive-specific filters when the initial archive load fails", async () => {
    const initialFilters = {
      ...createDefaultLibraryFilters(),
      series: ["Old Series"],
      subjects: ["Old Subject"],
      languages: ["fr"],
      publishers: ["Old Press"],
      readingStatuses: ["in-progress" as const],
      favoritesOnly: true,
      missingMetadata: true,
      missingCover: true,
    };
    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        filters: initialFilters,
      },
    });
    const updatePreferences = vi.spyOn(appPreferencesStore, "update");
    const loadController = createBooksLoadController();
    const storage = createStorage({
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(storage);
    suite.trackRoot(session.root);

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([]);
      loadController.fail();
      await Promise.resolve();
    });

    expect(appPreferencesStore.getSnapshot().library.filters).toEqual(initialFilters);
    expect(updatePreferences).not.toHaveBeenCalled();
    expect(session.container.textContent).toContain("The active archive could not be loaded.");
  });

  it("prunes filters only after a failed archive load is successfully retried", async () => {
    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        filters: {
          ...createDefaultLibraryFilters(),
          series: ["Shared Series", "Old Series"],
          subjects: ["Shared Subject", "Old Subject"],
          languages: ["en", "fr"],
          publishers: ["Shared Press", "Old Press"],
          readingStatuses: ["unread"],
          favoritesOnly: true,
        },
      },
    });
    const updatePreferences = vi.spyOn(appPreferencesStore, "update");
    const loadController = createBooksLoadController();
    const storage = createStorage({
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(storage);
    suite.trackRoot(session.root);

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([]);
      loadController.fail();
      await Promise.resolve();
    });

    expect(updatePreferences).not.toHaveBeenCalled();

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([
        {
          addedAt: "1",
          fileName: "Book.epub",
          id: "book",
          isFavorite: false,
          originalTitle: "Book",
          sourceMetadata: {
            title: "Book",
            creator: "Author",
            series: "Shared Series",
            subjects: ["Shared Subject"],
            language: "en",
            publisher: "Shared Press",
          },
          updatedAt: "1",
        },
      ]);
      loadController.finishLoading();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(appPreferencesStore.getSnapshot().library.filters).toEqual({
      ...createDefaultLibraryFilters(),
      series: ["Shared Series"],
      subjects: ["Shared Subject"],
      languages: ["en"],
      publishers: ["Shared Press"],
      readingStatuses: ["unread"],
      favoritesOnly: true,
    });
    expect(updatePreferences).toHaveBeenCalledTimes(1);
  });

  it("ignores stale books from the previous archive while the next archive loads", async () => {
    const archiveA = readyState;
    const archiveB: ArchiveState = {
      ...readyState,
      path: "E:\\Books",
      archive: {
        ...readyState.archive,
        id: "archive-b",
        displayName: "Archive B",
        rootPath: "E:\\Books",
      },
    };
    let currentArchive = archiveA;
    let notifyArchiveChange: (() => void) | undefined;
    vi.mocked(archiveStore.getSnapshot).mockImplementation(() => currentArchive);
    vi.mocked(archiveStore.subscribe).mockImplementation((listener) => {
      notifyArchiveChange = listener;
      return () => true;
    });
    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        filters: {
          ...createDefaultLibraryFilters(),
          series: ["Archive B Series", "Old Series"],
          subjects: ["Archive B Subject", "Old Subject"],
          languages: ["en", "fr"],
          publishers: ["Archive B Press", "Old Press"],
        },
      },
    });
    const updatePreferences = vi.spyOn(appPreferencesStore, "update");
    const loadController = createBooksLoadController();
    const storage = createStorage({
      getLibrarySnapshot: loadController.getLibrarySnapshot,
      observeLibrarySnapshot: loadController.observeLibrarySnapshot,
    });
    const session = await renderLibraryPage(storage);
    suite.trackRoot(session.root);
    const archiveASnapshot = loadController.currentSnapshot();

    await act(async () => {
      loadController.startLoading();
      currentArchive = archiveB;
      notifyArchiveChange?.();
      loadController.replaceArchive(archiveB.archive.rootPath);
      await Promise.resolve();
    });

    await act(async () => {
      loadController.publishSnapshot({
        ...archiveASnapshot,
        books: [
          {
            addedAt: "1",
            fileName: "Old.epub",
            id: "old-book",
            isFavorite: false,
            originalTitle: "Old",
            sourceMetadata: {
              title: "Old",
              creator: "Author",
              series: "Old Series",
              subjects: ["Old Subject"],
              language: "fr",
              publisher: "Old Press",
            },
            updatedAt: "1",
          },
        ],
        hasData: true,
        loadState: "ready",
      });
      await Promise.resolve();
    });

    expect(updatePreferences).not.toHaveBeenCalled();

    await act(async () => {
      loadController.startLoading();
      loadController.publishBooks([
        {
          addedAt: "1",
          fileName: "New.epub",
          id: "new-book",
          isFavorite: false,
          originalTitle: "New",
          sourceMetadata: {
            title: "New",
            creator: "Author",
            series: "Archive B Series",
            subjects: ["Archive B Subject"],
            language: "en",
            publisher: "Archive B Press",
          },
          updatedAt: "1",
        },
      ]);
      loadController.finishLoading();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(appPreferencesStore.getSnapshot().library.filters).toEqual({
      ...createDefaultLibraryFilters(),
      series: ["Archive B Series"],
      subjects: ["Archive B Subject"],
      languages: ["en"],
      publishers: ["Archive B Press"],
    });
    expect(updatePreferences).toHaveBeenCalledTimes(1);
  });

  it("retains folder and series display preferences across route changes and archive remounts", async () => {
    const folder: Folder = {
      id: "folder-fiction",
      name: "Fiction",
      parentId: null,
      relativePath: "Fiction",
      parentPath: null,
      createdAt: "1",
      updatedAt: "1",
    };
    const book: Book = {
      addedAt: "1",
      fileName: "Volume.epub",
      folderId: folder.id,
      id: "series-volume",
      isFavorite: false,
      originalTitle: "Volume",
      relativePath: "Fiction/Volume.epub",
      sourceMetadata: { series: "Shared Series", volume: "1" },
      updatedAt: "1",
    };
    const archiveB = {
      ...readyState,
      path: "E:\\Books",
      archive: {
        ...readyState.archive,
        id: "archive-b",
        displayName: "Archive B",
        rootPath: "E:\\Books",
      },
      archives: [
        ...readyState.archives,
        {
          ...readyState.archive,
          id: "archive-b",
          displayName: "Archive B",
          rootPath: "E:\\Books",
        },
      ],
    } satisfies Extract<ArchiveState, { status: "ready" }>;
    let currentArchive: Extract<ArchiveState, { status: "ready" }> = readyState;
    let notifyArchiveChange: (() => void) | undefined;
    vi.mocked(archiveStore.getSnapshot).mockImplementation(() => currentArchive);
    vi.mocked(archiveStore.subscribe).mockImplementation((listener) => {
      notifyArchiveChange = listener;
      return () => true;
    });

    const currentPreferences = appPreferencesStore.getSnapshot();
    await appPreferencesStore.update({
      library: {
        ...currentPreferences.library,
        collections: {
          ...currentPreferences.library.collections,
          folders: { cardSize: "small", sortBy: "name", viewMode: "list" },
          series: { cardSize: "large", sortBy: "title", viewMode: "grid" },
        },
      },
    });

    const loadController = createBooksLoadController([folder], [book]);
    const session = await renderLibraryPage(
      createStorage({
        getLibrarySnapshot: loadController.getLibrarySnapshot,
        observeLibrarySnapshot: loadController.observeLibrarySnapshot,
      }),
      "/?view=folders&archiveId=archive-books",
    );
    suite.trackRoot(session.root);
    act(() => loadController.publishModel([book], [folder]));

    const sidebarButton = (label: string) => {
      const button = Array.from(
        session.container.querySelectorAll<HTMLButtonElement>("button.nav-item"),
      ).find((candidate) => candidate.textContent?.includes(label));
      if (!button) throw new Error(`Sidebar button ${label} was not rendered.`);
      return button;
    };
    const chooseSort = async (label: "Most books" | "Most volumes") => {
      const option = Array.from(
        session.container.querySelectorAll<HTMLElement>('[role="option"]'),
      ).find((candidate) => candidate.textContent?.includes(label));
      if (!option) throw new Error(`Sort option ${label} was not rendered.`);
      await act(async () => activateSelectOption(option));
    };

    expect(
      session.container
        .querySelector(".folder-browser__items")
        ?.getAttribute("data-folder-card-size"),
    ).toBe("small");

    await act(async () => {
      session.container
        .querySelector<HTMLButtonElement>('[role="radio"][aria-label="Cards"]')
        ?.click();
      session.container.querySelector<HTMLButtonElement>('[aria-label="Sort folders"]')?.click();
    });
    await chooseSort("Most books");

    expect(appPreferencesStore.getSnapshot().library.collections.folders).toEqual({
      cardSize: "small",
      sortBy: "most-books",
      viewMode: "cards",
    });

    await act(async () => sidebarButton("Series").click());
    await waitForSeriesOverview(session.container);
    await act(async () => {
      session.container
        .querySelector<HTMLButtonElement>('[role="radio"][aria-label="List"]')
        ?.click();
      session.container.querySelector<HTMLButtonElement>('[aria-label="Sort series"]')?.click();
    });
    await chooseSort("Most volumes");

    expect(appPreferencesStore.getSnapshot().library.collections.series).toEqual({
      cardSize: "large",
      sortBy: "most-volumes",
      viewMode: "list",
    });

    await act(async () => sidebarButton("Folders").click());
    expect(
      session.container
        .querySelector('[role="radio"][aria-label="Cards"]')
        ?.getAttribute("aria-checked"),
    ).toBe("true");
    expect(
      session.container.querySelector<HTMLButtonElement>('[aria-label="Sort folders"]')
        ?.textContent,
    ).toContain("Most books");

    await act(async () => sidebarButton("Series").click());
    await waitForSeriesOverview(session.container);
    currentArchive = archiveB;
    await act(async () => {
      notifyArchiveChange?.();
      loadController.replaceArchive(archiveB.archive.rootPath);
      loadController.publishModel([book], [folder]);
      await Promise.resolve();
    });

    await act(async () => sidebarButton("Series").click());
    await waitForSeriesOverview(session.container);
    expect(
      session.container
        .querySelector('[role="radio"][aria-label="List"]')
        ?.getAttribute("aria-checked"),
    ).toBe("true");
    expect(
      session.container.querySelector<HTMLButtonElement>('[aria-label="Sort series"]')?.textContent,
    ).toContain("Most volumes");
    expect(
      session.container.querySelector(".series-grid")?.getAttribute("data-series-card-size"),
    ).toBe("large");
  });
});
