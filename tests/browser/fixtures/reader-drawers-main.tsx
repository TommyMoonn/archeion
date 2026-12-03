import "./reader-interactions-main";
import { useLayoutEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { Rendition } from "epubjs";
import { readerPageClass } from "../../../src/features/reader/readerPresentationStyles";
import { ReaderSideDrawer } from "../../../src/features/reader/ReaderSideDrawer";
import { LazyReaderNavigationPanel } from "../../../src/features/reader/LazyReaderNavigationPanel";
import { LazyReaderSearchPanel } from "../../../src/features/reader/LazyReaderSearchPanel";
import { LazyReaderAnnotationsPanel } from "../../../src/features/reader/LazyReaderAnnotationsPanel";
import { useReaderPanelPrewarm } from "../../../src/features/reader/useReaderPanelPrewarm";
import type { ReaderPublicationSearchResult } from "../../../src/features/reader/readerPublicationSearch";
import {
  navigationPanelModule,
  searchPanelModule,
  annotationsPanelModule,
} from "../../../src/features/reader/readerPanelModules";
import { ReaderSettingsPanel } from "../../../src/features/reader/ReaderSettingsPanel";
import { useReaderSideSurface } from "../../../src/features/reader/useReaderSideSurface";
import { ReaderSideSurfaceDismissContext } from "../../../src/features/reader/readerSideSurfaceDismissal";
import { createInstalledFontCatalog } from "../../../src/storage/installedFontCatalog";
import type { Annotation } from "../../../src/types/annotation";
import { defaultReaderSettings, type ReaderNavigationState } from "../../../src/types/reader";
import type { ReaderTransitionRequest } from "../../../src/features/reader/useReaderControlledTransitions";

const fixtureParams = new URLSearchParams(location.search);
const chapters = fixtureParams.has("chapters")
  ? Array.from({ length: 13 }, (_, index) => ({
      id: `chapter-${index + 1}`,
      depth: index,
      href: "chapter.xhtml",
      target: "chapter.xhtml",
      position: {},
      label: index === 1 ? "Chapter 2 " + "LongChapterTitle".repeat(8) : `Chapter ${index + 1}`,
    }))
  : [];
const navigation: ReaderNavigationState = {
  chapters,
  currentChapterId: chapters[0]?.id,
  landmarks: [],
  pageReferences: [],
  status: "ready",
};
const searchResult: ReaderPublicationSearchResult = {
  id: "match-1",
  chapterLabel: "Chapter 1",
  excerpt: "Before fixture after",
  excerptMatch: { start: 7, end: 14 },
  matchedText: "fixture",
  position: { spineIndex: 0, matchIndex: 0 },
  target: "chapter.xhtml",
};
const showSearchResult = fixtureParams.has("result");
const annotationDate = "2026-07-12T00:00:00.000Z";
const longNote = "A long note with a sentence that wraps in the Reader. ".repeat(12);
const fixtureAnnotations: Annotation[] = [
  {
    cfiRange: "epubcfi(/6/2)",
    createdAt: annotationDate,
    id: "bookmark",
    label: "Opening",
    type: "bookmark",
    updatedAt: annotationDate,
  },
  {
    anchorStatus: "detached",
    cfiRange: "epubcfi(/6/4,/1:0,/1:12)",
    color: "rose",
    createdAt: annotationDate,
    id: "highlight",
    note: longNote,
    selectedText: "A passage from the book.",
    type: "highlight",
    updatedAt: annotationDate,
  },
];
const fontCatalog = createInstalledFontCatalog(async () => []);
const ignore = () => undefined;
const succeed = async () => true;
const ownReaderInteraction = (owned: boolean) =>
  window.readerInteractions.setInteractionBlocked(owned);
const root = createRoot(document.getElementById("drawer-root")!);
const originalResize = Rendition.prototype.resize;
let resizeCalls = 0;
Rendition.prototype.resize = function (...args) {
  resizeCalls++;
  return originalResize.apply(this, args);
};
let drawerApi: ReturnType<typeof useReaderSideSurface<never>>;
let resolveData: () => void;
let switchBook: () => void;
let prewarm: () => void;

export function Drawers() {
  const [loading, setLoading] = useState(fixtureParams.has("pending"));
  const [book, setBook] = useState(1);
  const [ready, setReady] = useState(false);
  useReaderPanelPrewarm(ready, book);
  useLayoutEffect(() => {
    resolveData = () => setLoading(false);
    switchBook = () => {
      setBook((value) => value + 1);
      setLoading(true);
    };
    prewarm = () => setReady(true);
  }, []);
  const [transitions] = useState(() => {
    let id = 0;
    const owner = { archiveId: null, readerIdentity: null };
    return {
      beginTransition: (): ReaderTransitionRequest => ({ id: ++id, owner }),
      ownsTransition: (request: ReaderTransitionRequest) => request.id === id,
      runAfterSettlement: async (action: () => void | Promise<void>) => {
        await action();
        return true;
      },
    };
  });
  const surfaces = useReaderSideSurface<never>({
    annotationId: () => "",
    onVisibilityOwnershipChange: ownReaderInteraction,
    transitions,
  });
  useLayoutEffect(() => {
    drawerApi = surfaces;
  }, [surfaces]);
  const api = surfaces;
  const { navigationButtonRef, searchButtonRef, annotationButtonRef, settingsButtonRef } = surfaces;
  const close = surfaces.closeTopmost;
  return (
    <ReaderSideSurfaceDismissContext.Provider value={api.dismissalController}>
      <div
        className={readerPageClass}
        style={
          {
            position: "absolute",
            background: "transparent",
            inset: 0,
            "--reader-header-clearance": "42px",
          } as React.CSSProperties
        }
      >
        <nav style={{ position: "absolute", top: 0, pointerEvents: "auto" }}>
          <button
            ref={navigationButtonRef}
            onClick={api.toggleNavigation}
            aria-expanded={api.navigationOpen}
          >
            Navigation
          </button>
          <button ref={searchButtonRef} onClick={api.toggleSearch} aria-expanded={api.searchOpen}>
            Search
          </button>
          <button
            ref={annotationButtonRef}
            onClick={api.toggleAnnotations}
            aria-expanded={api.annotationsOpen}
          >
            Annotations
          </button>
          <button
            ref={settingsButtonRef}
            onClick={api.toggleSettings}
            aria-expanded={api.settingsOpen}
          >
            Appearance
          </button>
        </nav>
        <ReaderSideDrawer key={book} open={api.surface !== null} onDismiss={close}>
          {api.surface ? (
            <>
              {api.navigationOpen ? (
                <LazyReaderNavigationPanel
                  onModuleReload={() => window.location.reload()}
                  navigation={{ ...navigation, status: loading ? "loading" : "ready" }}
                  onClose={api.closeNavigation}
                  onNavigate={fixtureParams.has("fail-navigation") ? async () => false : succeed}
                />
              ) : null}
              {api.searchOpen ? (
                <LazyReaderSearchPanel
                  onModuleReload={() => window.location.reload()}
                  onClose={api.closeSearch}
                  onActivateResult={succeed}
                  onNextResult={succeed}
                  onPreviousResult={succeed}
                  onQueryChange={ignore}
                  state={{
                    error: null,
                    query: loading || showSearchResult ? "fixture" : "",
                    requestRevision: 0,
                    results: !loading && showSearchResult ? [searchResult] : [],
                    selectedResult: !loading && showSearchResult ? searchResult : null,
                    status: loading ? "searching" : showSearchResult ? "ready" : "idle",
                    truncated: false,
                  }}
                />
              ) : null}
              {api.annotationsOpen ? (
                <LazyReaderAnnotationsPanel
                  onModuleReload={() => window.location.reload()}
                  annotations={fixtureParams.has("annotations") ? fixtureAnnotations : []}
                  currentAnnotationId={fixtureParams.has("annotations") ? "bookmark" : undefined}
                  loadStatus={loading ? "loading" : "ready"}
                  navigation={navigation}
                  onClose={api.closeAnnotations}
                  onEditNote={succeed}
                  onExport={async () => ({ status: "cancelled" })}
                  onNavigate={succeed}
                  onRecover={async () => ({ kind: "failed" })}
                  onRecolorHighlight={succeed}
                  onReload={succeed}
                  onRemove={succeed}
                  onUpdateBookmarkLabel={succeed}
                />
              ) : null}
              {api.settingsOpen ? (
                <ReaderSettingsPanel
                  fontCatalog={fontCatalog}
                  layoutCapability="reflowable"
                  onClose={api.closeSettings}
                  onReaderThemeCommit={ignore}
                  onReaderThemeOpen={ignore}
                  onSettingsCommit={ignore}
                  persistenceFailed={false}
                  readerThemeCatalogError={null}
                  readerThemeEntries={[]}
                  readerThemeSelection={{ kind: "builtin", id: "light" }}
                  settings={defaultReaderSettings}
                  presentation="archeion"
                  presentationStatus="idle"
                  onPresentationCommit={ignore}
                  onPresentationRetry={ignore}
                />
              ) : null}
            </>
          ) : null}
        </ReaderSideDrawer>
      </div>
    </ReaderSideSurfaceDismissContext.Provider>
  );
}

declare global {
  interface Window {
    readerDrawer: {
      show: (kind: "navigation" | "search" | "annotations" | "settings") => void;
      close: () => void;
      dispose: () => void;
      resizeCalls: () => number;
      resolveData: () => void;
      switchBook: () => void;
      prewarm: () => void;
      warmPanels: () => Promise<void>;
    };
  }
}
window.readerDrawer = {
  show: (kind) => flushSync(() => drawerApi.transition(kind)),
  close: () =>
    flushSync(() => {
      drawerApi.closeTopmost();
    }),
  dispose: () => {
    root.unmount();
    ownReaderInteraction(false);
    Rendition.prototype.resize = originalResize;
  },
  resizeCalls: () => resizeCalls,
  resolveData: () => flushSync(resolveData),
  switchBook: () => flushSync(switchBook),
  prewarm: () => flushSync(prewarm),
  warmPanels: async () => {
    await Promise.all([
      navigationPanelModule.preload(),
      searchPanelModule.preload(),
      annotationsPanelModule.preload(),
    ]);
  },
};
flushSync(() => root.render(<Drawers />));
