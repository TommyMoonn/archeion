import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { defaultAppPreferences, type AppPreferences } from "../../../src/types/appSettings";
import type { ArchiveScan } from "../../../src/storage/reconcileLibraryState";
import { shellStressThemes } from "../../fixtures/themes/shellStressThemes";
import { buildReaderFixture } from "../../fixtures/reader/readerFixtures";
import { emit } from "@tauri-apps/api/event";
import tideCover from "../../../website/static/assets/images/cover-tide.svg?url";
import orbitCover from "../../../website/static/assets/images/cover-orbit.svg?url";
import relayCover from "../../../website/static/assets/images/cover-relay.svg?url";
import quietCover from "../../../website/static/assets/images/cover-quiet.svg?url";
import {
  APP_UPDATE_CHANGED_EVENT,
  type AppUpdateSnapshot,
} from "../../../src/features/updates/appUpdateTypes";

export const catalogSizes = [0, 2, 48, 49, 50, 500, 3000] as const;

function fixtureDelay(value: string | null, fallback: number): number {
  const delay = value === null ? fallback : Number(value);
  if (!Number.isInteger(delay) || delay < 0 || delay > 10_000)
    throw new Error("Fixture delay must be between 0 and 10000ms");
  return delay;
}

/** Generated identities only. No file system, network archive or personal data access. */
export async function installUIStabilityBackend(params: URLSearchParams) {
  const coldStart = params.has("holdColdStart")
    ? new Promise<void>((resolve) => {
        window.addEventListener("fixture:release-cold-start", () => resolve(), { once: true });
      })
    : Promise.resolve();
  const settingsDelay = fixtureDelay(params.get("settingsDelay"), 80);
  const sourceDelay = fixtureDelay(params.get("sourceDelay"), 100);
  const archiveDelay = fixtureDelay(params.get("archiveDelay"), 100);
  const heldRegistry = params.has("holdArchiveRegistry")
    ? new Promise<void>((resolve) => {
        window.addEventListener("fixture:release-archive-registry", () => resolve(), {
          once: true,
        });
      })
    : null;
  const archiveRegistryDelay = fixtureDelay(params.get("archiveRegistryDelay"), 0);
  const heldScan = params.has("holdInitialScan")
    ? new Promise<void>((resolve) => {
        window.addEventListener("fixture:release-initial-scan", () => resolve(), { once: true });
      })
    : null;
  const scanDelay = fixtureDelay(params.get("scanDelay"), 80);
  const progressDelay = fixtureDelay(params.get("progressDelay"), 0);
  let sourceFailure = params.get("sourceFailure") === "once";
  let archiveFailure = params.get("archiveFailure") === "once";
  let scanFailure = params.get("scanFailure") === "once";
  const settingsFailure = params.get("settingsFailure");
  const firstSettingsDocument = sessionStorage.getItem("utility-settings-document") === null;
  sessionStorage.setItem("utility-settings-document", "opened");
  if (settingsFailure && !["unavailable", "hang-once", "reject-once"].includes(settingsFailure))
    throw new Error("Unsupported settings failure");
  const themeDelay = fixtureDelay(params.get("themeDelay"), 0);
  const themeFailure = params.get("themeFailure");
  if (themeFailure && !["missing", "corrupt"].includes(themeFailure))
    throw new Error("Unsupported theme failure");
  let count = Number(params.get("count") ?? 50);
  if (!catalogSizes.includes(count as (typeof catalogSizes)[number]))
    throw new Error("Unsupported catalog size");
  const archives = ["a", "b"].map((id) => ({
    id,
    displayName: `Synthetic ${id}`,
    rootPath: `fixture-${id}`,
    createdAt: "1",
    lastOpenedAt: "1",
  }));
  let active = "a";
  let revision = 0;
  let themeReads = 0;
  let themeReadsCompleted = 0;
  const windowMode = params.get("window") ?? "main";
  if (!["main", "about", "settings", "archive-manager", "theme-manager"].includes(windowMode))
    throw new Error("Unsupported window mode");
  const revealKey = `utility-revealed:${windowMode}:${params.get("windowInstance")}`;
  let nativeVisible = windowMode !== "main" && sessionStorage.getItem(revealKey) === "true";
  const utilityEvents: Array<{ kind: string; time: number; shell: boolean }> = [];
  const unexpected: string[] = [];
  let update: AppUpdateSnapshot = {
    revision: 1,
    supported: true,
    currentVersion: "1.7.0",
    status: "idle",
    available: null,
    downloadedBytes: 0,
    totalBytes: null,
    error: null,
    prompt: {
      snoozedVersion: null,
      snoozedUntil: null,
      restartDeferred: false,
      completedVersion: null,
    },
  };
  const preferences: AppPreferences = structuredClone(defaultAppPreferences);
  const savedDetails: unknown = JSON.parse(
    sessionStorage.getItem("ui-stability-book-details") ?? "null",
  );
  if (
    savedDetails &&
    typeof savedDetails === "object" &&
    "detailsPinned" in savedDetails &&
    "detailsWidth" in savedDetails
  ) {
    preferences.library.detailsPinned = savedDetails.detailsPinned === true;
    if (typeof savedDetails.detailsWidth === "number")
      preferences.library.detailsWidth = savedDetails.detailsWidth;
  }
  preferences.library.collections.books.viewMode = params.get("view") === "list" ? "list" : "grid";
  const cardSize = params.get("cardSize");
  if (cardSize === "small" || cardSize === "large")
    preferences.library.collections.books.cardSize = cardSize;
  const seriesCardSize = params.get("seriesCardSize");
  if (seriesCardSize === "small" || seriesCardSize === "large")
    preferences.library.collections.series.cardSize = seriesCardSize;
  const folderCardSize = params.get("folderCardSize");
  if (folderCardSize === "small" || folderCardSize === "large")
    preferences.library.collections.folders.cardSize = folderCardSize;
  const folderView = params.get("folderView");
  if (folderView === "list" || folderView === "cards")
    preferences.library.collections.folders.viewMode = folderView;
  preferences.automaticallyCheckForUpdates = false;
  preferences.rememberWindowState = false;
  preferences.restoreLastReader = false;
  preferences.showContinueReading = false;
  preferences.appearance.animationsEnabled = params.get("motion") !== "off";
  preferences.reader.progressPlacement = params.get("progress") === "side" ? "side" : "top";
  preferences.filesAndMetadata.liveWatcherEnabled = false;
  const theme = params.get("theme") ?? "dark";
  if (!["dark", "light", "system-light", "system-dark", "custom"].includes(theme))
    throw new Error("Unsupported theme");
  preferences.appTheme =
    theme === "custom"
      ? { kind: "custom", id: "shell-distinct" }
      : theme.startsWith("system-")
        ? { kind: "system" }
        : { kind: "builtin", id: theme as "dark" | "light" };
  const readerTheme = params.get("reader") ?? "light";
  if (!["light", "dark", "sepia"].includes(readerTheme))
    throw new Error("Unsupported Reader theme");
  preferences.readerTheme = { kind: "builtin", id: readerTheme as "light" | "dark" | "sepia" };
  const epub = await buildReaderFixture("nested-prose");
  // Native storage supplies opaque raster bytes. SVG under an octet-stream Blob is not decodable.
  const canvas = document.createElement("canvas");
  canvas.width = 120;
  canvas.height = 180;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("Synthetic cover canvas is unavailable");
  context.fillStyle = "#607080";
  context.fillRect(0, 0, canvas.width, canvas.height);
  const coverBytes: ArrayBuffer[] = [];
  const artwork =
    params.get("covers") === "artwork" ? [tideCover, orbitCover, relayCover, quietCover] : [null];
  for (const source of artwork) {
    if (source) {
      const image = new Image();
      await new Promise<void>((resolve, reject) => {
        image.onload = () => resolve();
        image.onerror = () => reject(new Error("Fixture artwork unavailable"));
        image.src = source;
      });
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
    }
    const cover = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob(
        (blob) => (blob ? resolve(blob) : reject(new Error("Synthetic PNG generation failed"))),
        "image/png",
      ),
    );
    coverBytes.push(await cover.arrayBuffer());
  }
  let metadata = { library: { version: 1, books: {} }, progress: { version: 1, progress: {} } };
  const annotationTime = "2026-08-01T00:00:00.000Z";
  const exportedAnnotations = {
    schema: "archeion.annotation-export",
    version: 1,
    exportedAt: annotationTime,
    books: ["fixture-book", "unmatched-book"].map((id) => ({
      id,
      title: "Same title",
      annotations: [
        {
          chapterLabel: "Chapter",
          annotation: {
            id: "fixture-bookmark",
            type: "bookmark",
            createdAt: annotationTime,
            updatedAt: annotationTime,
          },
        },
      ],
    })),
  };
  let importedAnnotations = { version: 1, books: {} };
  let annotationRevision = 0;
  const registry = () => ({ version: 1, archives, lastOpenedArchiveId: active });
  const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
  function scan(): ArchiveScan {
    const folderPaths = params.has("folders")
      ? [
          "Fiction",
          "Fiction/Mystery",
          "Fiction/Mystery/Classic",
          "Nonfiction",
          "Reference and archival editions with a very long name",
          ...Array.from(
            { length: 16 },
            (_, index) => `Shelf ${String(index + 1).padStart(2, "0")}`,
          ),
        ]
      : [];
    if (params.has("deepFolders")) {
      let path = "Fiction/Mystery/Classic";
      for (let depth = 1; depth <= 12; depth++) {
        path += `/Level ${depth}`;
        folderPaths.push(path);
      }
    }
    return {
      folders: folderPaths.map((relativePath, index) => ({
        id: `fixture-folder-${index}`,
        name: relativePath.split("/").at(-1) ?? relativePath,
        relativePath,
        parentPath: relativePath.includes("/")
          ? relativePath.slice(0, relativePath.lastIndexOf("/"))
          : null,
      })),
      books: Array.from({ length: count }, (_, i) => ({
        discoveryId: `${active}-${i}`,
        relativePath: `Book-${String(i).padStart(4, "0")}.epub`,
        fileName: `Book-${String(i).padStart(4, "0")}.epub`,
        folderPath: "",
        size: epub.byteLength + i,
        modifiedAt: 1,
        ...(params.has("series")
          ? {
              sourceMetadata: {
                series: i < 4 ? "Star Saga" : `Series ${Math.floor(i / 4)}`,
                volume: String(i % 4 === 3 ? 5 : (i % 4) + 1),
                creator: "Fixture author",
              },
            }
          : {}),
        ...(params.has("longBookMetadata") && i === 0
          ? {
              sourceMetadata: {
                title: "Book-0000 A comprehensively annotated history of imaginary libraries",
                creator: "A very long author name that exceeds the width of a book card",
              },
            }
          : {}),
      })),
    };
  }
  Object.defineProperty(window, "isTauri", { value: true, configurable: true });
  mockWindows(windowMode);
  mockIPC(
    async (command, args) => {
      const input = args as Record<string, unknown>;
      switch (command) {
        case "cold_start_epub":
          await coldStart;
          return null;
        case "managed_window_shell_ready":
          utilityEvents.push({
            kind: "shell-ready",
            time: performance.now(),
            shell: Boolean(document.querySelector(".window-app main")),
          });
          if (String(input.instance) !== params.get("windowInstance"))
            throw new Error("Wrong window instance");
          if (!nativeVisible)
            utilityEvents.push({
              kind: "native-show",
              time: performance.now(),
              shell: Boolean(document.querySelector(".window-app main")),
            });
          nativeVisible = true;
          sessionStorage.setItem(revealKey, "true");
          return;
        case "load_app_settings_snapshot": {
          const attempts = Number(sessionStorage.getItem("utility-settings-reads") ?? 0) + 1;
          sessionStorage.setItem("utility-settings-reads", String(attempts));
          if (settingsFailure === "hang-once" && attempts === 1) {
            // The original read remains unresolved. Only a new document can recover.
            return await new Promise(() => undefined);
          }
          await delay(settingsDelay);
          if (
            settingsFailure === "unavailable" ||
            (settingsFailure === "reject-once" && firstSettingsDocument)
          )
            throw new Error("Synthetic settings unavailable");
          return { revision, preferences };
        }
        case "update_app_settings": {
          if (params.has("settingsSaveFailure")) throw new Error("Synthetic settings save failure");
          // Exercise the real normalization/mutation owner, preserving snapshot revisions.
          const { applyAppSettingsMutation } =
            await import("../../../src/stores/appPreferencesStore");
          const next = applyAppSettingsMutation(
            preferences,
            input.mutation as Parameters<typeof applyAppSettingsMutation>[1],
          );
          Object.assign(preferences, next);
          sessionStorage.setItem(
            "ui-stability-book-details",
            JSON.stringify({
              detailsPinned: preferences.library.detailsPinned,
              detailsWidth: preferences.library.detailsWidth,
            }),
          );
          return { revision: ++revision, preferences };
        }
        case "load_archive_registry":
          if (heldRegistry) {
            document.documentElement.dataset.fixtureArchiveRegistryStarted = "true";
            await heldRegistry;
          }
          if (archiveRegistryDelay) await delay(archiveRegistryDelay);
          return registry();
        case "validate_archive_path":
          return true;
        case "activate_archive":
          await delay(archiveDelay);
          if (archiveFailure) {
            archiveFailure = false;
            throw new Error("Synthetic unavailable archive");
          }
          active = String(input.archiveId);
          metadata = { library: { version: 1, books: {} }, progress: { version: 1, progress: {} } };
          return registry();
        case "load_archive_metadata":
          return metadata;
        case "scan_archive":
          if (heldScan) {
            document.documentElement.dataset.fixtureScanStarted = "true";
            await heldScan;
          }
          await delay(scanDelay);
          if (active === "b" && scanFailure) {
            scanFailure = false;
            throw new Error("Synthetic archive scan failure");
          }
          return scan();
        case "request_epub_duplicate_analysis":
          if (params.has("holdIntegrityRead")) {
            document.documentElement.dataset.fixtureIntegrityReadStarted = "true";
            await new Promise<void>((resolve) => {
              window.addEventListener("fixture:release-integrity-read", () => resolve(), {
                once: true,
              });
            });
          }
          throw new Error("Synthetic duplicate analysis failure");
        case "read_epub_file":
          await delay(sourceDelay);
          if (sourceFailure) {
            sourceFailure = false;
            throw new Error("Synthetic missing EPUB");
          }
          return epub.buffer;
        case "load_epub_cover":
          return coverBytes[
            (Number(String(input.bookId).split("-").at(-1)) || 0) % coverBytes.length
          ];
        case "load_annotations_metadata":
          return { metadata: importedAnnotations, revision: String(annotationRevision) };
        case "load_archive_annotation_snapshot":
          return {
            activationRevision: 1,
            annotationRevision: String(annotationRevision),
            annotations: importedAnnotations,
            library: {
              version: 1,
              books: {
                "fixture-book": { relativePath: "fixture.epub", updatedAt: annotationTime },
              },
            },
          };
        case "plugin:dialog|open":
          return "C:/example/annotations.json";
        case "read_annotation_import_file":
          return new TextEncoder().encode(JSON.stringify(exportedAnnotations)).buffer;
        case "import_archive_annotations": {
          const batch = input.batch as { additions: Record<string, unknown[]> };
          importedAnnotations = {
            version: 1,
            books: Object.fromEntries(
              Object.entries(batch.additions).map(([id, annotations]) => [id, { annotations }]),
            ),
          };
          annotationRevision += 1;
          return;
        }
        case "save_library_metadata":
          metadata.library = input.metadata as typeof metadata.library;
          return;
        case "save_progress_metadata":
          await delay(progressDelay);
          metadata.progress = input.metadata as typeof metadata.progress;
          return;
        case "save_annotations_metadata":
          if (params.has("annotationWriteFailure"))
            throw new Error("Synthetic annotation write failure");
          if (input.expectedRevision !== String(annotationRevision)) return null;
          importedAnnotations = input.metadata as typeof importedAnnotations;
          return String(++annotationRevision);
        case "initialize_archive_metadata":
        case "maintain_cover_cache":
          return;
        case "write_epub_metadata":
          await delay(400);
          throw new Error("Synthetic write failure; no file was changed");
        case "list_theme_packages":
          return ["shell-distinct"];
        case "read_theme_manifest":
          themeReads += 1;
          await delay(themeDelay);
          themeReadsCompleted += 1;
          if (themeFailure === "missing") throw new Error("Synthetic missing theme");
          if (themeFailure === "corrupt") return "invalid json";
          return JSON.stringify(shellStressThemes.distinct);
        case "prepare_app_appearance":
          return;
        case "load_theme_catalog_revision":
          return { revision: 0 };
        case "refresh_theme_catalog":
          return { revision: 0 };
        case "list_installed_font_families":
          return [];
        case "list_installed_dictionaries":
          return [];
        case "plugin:app|version":
          return "1.7.0";
        case "plugin:window|is_maximized":
        case "plugin:window|is_fullscreen":
          return false;
        case "plugin:window|scale_factor":
          return devicePixelRatio;
        case "plugin:window|is_visible":
          return nativeVisible;
        case "plugin:window|show":
          nativeVisible = true;
          return;
        case "plugin:window|hide":
        case "plugin:window|close":
          nativeVisible = false;
          return;
        case "plugin:window|set_focus":
          return;
        case "focus_main_window":
          nativeVisible = true;
          return;
        case "get_app_update_snapshot":
          return update;
        default:
          unexpected.push(command);
          throw new Error(`Unexpected stability fixture command: ${command}`);
      }
    },
    { shouldMockEvents: true },
  );
  return {
    utilityEvents,
    themeReadStarted: () => themeReads > 0,
    themeReadSettled: () => themeReads > 0 && themeReadsCompleted === themeReads,
    unexpected,
    windowMode,
    preferences,
    async setUpdate(patch: Partial<AppUpdateSnapshot>) {
      update = { ...update, ...patch, revision: update.revision + 1 };
      await emit(APP_UPDATE_CHANGED_EVENT, update);
    },
    setCount(next: number) {
      if (!catalogSizes.includes(next as (typeof catalogSizes)[number]))
        throw new Error("Unsupported catalog size");
      count = next;
    },
    state: () => ({ archive: active, nativeVisible }),
  };
}
