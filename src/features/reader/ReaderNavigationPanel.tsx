import { BookOpenText, Check, Flag, Hash, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";

import { Input } from "../../components/Input";
import { Button } from "../../components/ui/button";
import type {
  ReaderChapter,
  ReaderLandmark,
  ReaderNavigationItem,
  ReaderNavigationState,
  ReaderPageReference,
} from "../../types/reader";
import {
  matchesReaderNavigationSearch,
  READER_CONTENTS_SEARCH_THRESHOLD,
  READER_PAGE_LIST_SEARCH_THRESHOLD,
} from "./readerNavigation";
import { ReaderSidePanel } from "./ReaderSidePanel";
import { ReaderPanelSkeleton } from "./ReaderPanelLoadingShells";
import { useReaderPanelFocus } from "./useReaderPanelFocus";

type ReaderNavigationCollection = "contents" | "landmarks" | "pages";

type ReaderNavigationPanelProps = {
  navigation: ReaderNavigationState;
  onClose: () => void;
  onNavigate: (itemId: string) => Promise<boolean>;
};

const navigationInputClass =
  "mx-reader-panel-inset mt-reader-panel-edge mb-reader-panel-gap w-auto flex-none border-reader-line bg-reader-surface text-reader-muted focus-within:border-reader-navigation-focus-line focus-within:bg-reader-field-focus [&_[data-slot=input-group-control]]:text-reader-strong [&_[data-slot=input-group-control]]:placeholder:text-reader-muted";

const navigationRowClass =
  "grid min-h-reader-navigation-row w-full items-center gap-reader-compact-gap border-transparent px-reader-panel-edge py-reader-panel-block text-start text-meta text-reader-muted transition-select control-hover:bg-reader-navigation-hover control-hover:text-reader-strong disabled:cursor-wait keyboard-navigation:focus-visible:border-reader-navigation-focus-line keyboard-navigation:focus-visible:bg-reader-surface keyboard-navigation:focus-visible:text-reader-strong keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:-outline-offset-2";

const COLLECTION_LABELS: Readonly<Record<ReaderNavigationCollection, string>> = Object.freeze({
  contents: "Contents",
  landmarks: "Landmarks",
  pages: "Pages",
});

export function ReaderNavigationPanel({
  navigation,
  onClose,
  onNavigate,
}: ReaderNavigationPanelProps) {
  const panelRef = useRef<HTMLElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const currentChapterRef = useRef<HTMLButtonElement>(null);
  const didFocusRef = useRef(false);
  const focusInitialTarget = useReaderPanelFocus();
  const [contentsQuery, setContentsQuery] = useState("");
  const [pageQuery, setPageQuery] = useState("");
  const [navigatingId, setNavigatingId] = useState<string>();
  const [navigationFailed, setNavigationFailed] = useState(false);
  const availableCollections = availableNavigationCollections(navigation);
  const [requestedCollection, setRequestedCollection] = useState<ReaderNavigationCollection>(
    () => availableCollections[0] ?? "contents",
  );
  const activeCollection = availableCollections.includes(requestedCollection)
    ? requestedCollection
    : (availableCollections[0] ?? "contents");
  const showContentsSearch =
    activeCollection === "contents" &&
    navigation.chapters.length > READER_CONTENTS_SEARCH_THRESHOLD;
  const pageListSearchEnabled =
    navigation.pageReferences.length > READER_PAGE_LIST_SEARCH_THRESHOLD;
  const showPageSearch = activeCollection === "pages" && pageListSearchEnabled;
  const showSearch = showContentsSearch || showPageSearch;
  const visibleChapters = useMemo(
    () => filterChapters(navigation.chapters, contentsQuery),
    [contentsQuery, navigation.chapters],
  );
  const visiblePageReferences = useMemo(
    () => filterPageReferences(navigation.pageReferences, pageListSearchEnabled ? pageQuery : ""),
    [navigation.pageReferences, pageListSearchEnabled, pageQuery],
  );

  useEffect(() => {
    if (navigation.status === "loading" || didFocusRef.current) return;
    didFocusRef.current = true;
    const focusTarget = showSearch
      ? searchRef.current
      : activeCollection === "contents"
        ? (currentChapterRef.current ?? panelRef.current)
        : panelRef.current;
    focusInitialTarget(focusTarget);
  }, [activeCollection, focusInitialTarget, navigation.status, showSearch]);

  useEffect(() => {
    if (activeCollection !== "contents" || !bodyRef.current || !currentChapterRef.current) {
      return;
    }
    revealWithinScrollContainer(bodyRef.current, currentChapterRef.current);
  }, [activeCollection, navigation.currentChapterId, navigation.status, visibleChapters]);

  async function selectItem(item: ReaderNavigationItem) {
    if (navigatingId) return;

    if (activeCollection === "contents" && item.id === navigation.currentChapterId) {
      onClose();
      return;
    }

    setNavigatingId(item.id);
    setNavigationFailed(false);
    const didNavigate = await onNavigate(item.id);

    if (didNavigate) {
      onClose();
      return;
    }

    setNavigatingId(undefined);
    setNavigationFailed(true);
  }

  const singleCollectionTitle =
    availableCollections.length === 1 ? COLLECTION_LABELS[availableCollections[0]!] : "Navigation";

  return (
    <ReaderSidePanel
      accessibleLabel="Book navigation"
      ariaBusy={navigation.status === "loading"}
      closeLabel="Close book navigation"
      eyebrow="Navigate"
      id="reader-publication-navigation"
      ignoreReaderShortcuts
      onClose={onClose}
      ref={panelRef}
      tabIndex={-1}
      title={singleCollectionTitle}
    >
      {navigation.status === "ready" && availableCollections.length > 1 ? (
        <div
          role="group"
          aria-label="Book navigation collections"
          className="flex flex-none gap-reader-panel-gap px-reader-panel-inset pt-reader-panel-edge pb-reader-panel-gap"
        >
          {availableCollections.map((collection) => (
            <Button
              aria-pressed={activeCollection === collection}
              className="min-h-control-compact border-transparent bg-transparent px-reader-compact-gap py-0 text-caption-size font-semibold text-reader-muted control-hover:bg-reader-surface control-hover:text-reader-strong aria-pressed:bg-reader-surface aria-pressed:text-reader-strong keyboard-navigation:focus-visible:border-reader-navigation-focus-line keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:-outline-offset-2"
              data-reader-inset-focus=""
              key={collection}
              onClick={() => {
                setRequestedCollection(collection);
                setNavigationFailed(false);
              }}
              size={null}
              type="button"
              variant={null}
            >
              {COLLECTION_LABELS[collection]}
            </Button>
          ))}
        </div>
      ) : null}

      {showContentsSearch ? (
        <Input
          className={navigationInputClass}
          icon={<Search aria-hidden="true" />}
          label="Search chapters"
          onChange={(event) => setContentsQuery(event.currentTarget.value)}
          placeholder="Search chapters"
          ref={searchRef}
          size="standard"
          type="search"
          value={contentsQuery}
        />
      ) : null}

      {showPageSearch ? (
        <Input
          className={navigationInputClass}
          icon={<Search aria-hidden="true" />}
          label="Find page"
          onChange={(event) => setPageQuery(event.currentTarget.value)}
          placeholder="Find page"
          ref={searchRef}
          size="standard"
          type="search"
          value={pageQuery}
        />
      ) : null}

      <div
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-reader-panel-title pt-reader-compact-gap pb-reader-float-inset scrollbar-gutter-stable"
        data-reader-navigation-scroll=""
        ref={bodyRef}
      >
        {navigation.status === "loading" ? <ReaderPanelSkeleton /> : null}

        {navigation.status === "ready" && availableCollections.length === 0 ? (
          <div className="flex min-h-reader-panel-message-min flex-col items-center justify-center gap-reader-panel-message-gap p-reader-panel-message text-center text-reader-muted">
            <BookOpenText
              aria-hidden="true"
              className="size-reader-panel-message-icon"
              strokeWidth={1.5}
            />
            <p className="m-0 mt-reader-panel-gap font-app-display text-title text-reader-strong">
              No book navigation
            </p>
            <span className="max-w-reader-panel-message-copy text-caption-size leading-reader-panel-copy">
              This book does not include usable Contents, Landmarks, or Page List entries.
            </span>
          </div>
        ) : null}

        {navigation.status === "ready" &&
        availableCollections.includes("contents") &&
        activeCollection === "contents" ? (
          <ContentsCollection
            chapters={visibleChapters}
            currentChapterId={navigation.currentChapterId}
            navigatingId={navigatingId}
            onClearSearch={() => setContentsQuery("")}
            onSelect={selectItem}
            currentChapterRef={currentChapterRef}
          />
        ) : null}

        {navigation.status === "ready" && activeCollection === "landmarks" ? (
          <LandmarksCollection
            landmarks={navigation.landmarks}
            navigatingId={navigatingId}
            onSelect={selectItem}
          />
        ) : null}

        {navigation.status === "ready" && activeCollection === "pages" ? (
          <PagesCollection
            pageReferences={visiblePageReferences}
            navigatingId={navigatingId}
            onClearSearch={() => setPageQuery("")}
            onSelect={selectItem}
            query={pageQuery}
          />
        ) : null}
      </div>

      {navigationFailed ? (
        <p
          className="m-0 flex-none border-0 border-t border-solid border-reader-navigation-error-line bg-reader-navigation-error px-reader-float-inset py-reader-compact-gap text-center text-caption-size text-reader-danger"
          data-tone="error"
          role="alert"
        >
          That destination could not be opened.
        </p>
      ) : null}
    </ReaderSidePanel>
  );
}

function ContentsCollection({
  chapters,
  currentChapterId,
  currentChapterRef,
  navigatingId,
  onClearSearch,
  onSelect,
}: {
  chapters: readonly ReaderChapter[];
  currentChapterId?: string;
  currentChapterRef: React.RefObject<HTMLButtonElement | null>;
  navigatingId?: string;
  onClearSearch: () => void;
  onSelect: (item: ReaderNavigationItem) => Promise<void>;
}) {
  if (chapters.length === 0) {
    return (
      <NavigationNoResults onClearSearch={onClearSearch}>No matching chapters</NavigationNoResults>
    );
  }

  return (
    <nav
      aria-label="Book chapters"
      className="grid gap-reader-panel-title"
      id="reader-navigation-contents"
    >
      {chapters.map((chapter) => {
        const isCurrent = chapter.id === currentChapterId;
        const isNavigating = chapter.id === navigatingId;

        return (
          <Button
            aria-current={isCurrent ? "location" : undefined}
            className={`${navigationRowClass} grid-cols-reader-navigation-chapters pl-reader-chapter-indent ${isCurrent ? "bg-reader-current-chapter text-reader-strong" : "bg-transparent"}`}
            data-reader-inset-focus=""
            disabled={navigatingId !== undefined}
            key={chapter.id}
            onClick={() => void onSelect(chapter)}
            ref={isCurrent ? currentChapterRef : undefined}
            size={null}
            style={{ "--reader-chapter-depth": Math.min(chapter.depth, 6) } as CSSProperties}
            type="button"
            variant={null}
          >
            <span className="min-w-0 wrap-anywhere">{chapter.label}</span>
            {isCurrent ? (
              <Check
                aria-hidden="true"
                className="size-icon-glyph-compact text-accent forced-colors:text-current forced-colors:forced-color-adjust-auto"
              />
            ) : null}
            {isNavigating ? <span className="sr-only">Opening</span> : null}
          </Button>
        );
      })}
    </nav>
  );
}

function LandmarksCollection({
  landmarks,
  navigatingId,
  onSelect,
}: {
  landmarks: readonly ReaderLandmark[];
  navigatingId?: string;
  onSelect: (item: ReaderNavigationItem) => Promise<void>;
}) {
  return (
    <nav
      aria-label="Book landmarks"
      className="grid gap-reader-panel-title"
      id="reader-navigation-landmarks"
    >
      {landmarks.map((landmark) => (
        <Button
          className={`${navigationRowClass} grid-cols-reader-navigation-landmarks bg-transparent`}
          data-reader-inset-focus=""
          disabled={navigatingId !== undefined}
          key={landmark.id}
          onClick={() => void onSelect(landmark)}
          size={null}
          type="button"
          variant={null}
        >
          <span aria-hidden="true" className="inline-grid place-items-center text-reader-muted">
            <Flag className="size-icon-glyph-compact" />
          </span>
          <span className="grid min-w-0 gap-reader-panel-title">
            <span className="min-w-0 wrap-anywhere">{landmark.label}</span>
            {landmark.semanticType ? (
              <span className="wrap-anywhere text-caption-size leading-reader-navigation-meta text-reader-muted">
                {landmark.semanticType}
              </span>
            ) : null}
          </span>
          {landmark.id === navigatingId ? <span className="sr-only">Opening</span> : null}
        </Button>
      ))}
    </nav>
  );
}

function PagesCollection({
  pageReferences,
  navigatingId,
  onClearSearch,
  onSelect,
  query,
}: {
  pageReferences: readonly ReaderPageReference[];
  navigatingId?: string;
  onClearSearch: () => void;
  onSelect: (item: ReaderNavigationItem) => Promise<void>;
  query: string;
}) {
  if (pageReferences.length === 0 && query.trim()) {
    return (
      <NavigationNoResults onClearSearch={onClearSearch}>
        No page labels match “{query.trim()}”
      </NavigationNoResults>
    );
  }

  return (
    <nav
      aria-label="Book pages"
      className="grid gap-reader-panel-title"
      id="reader-navigation-pages"
    >
      {pageReferences.map((pageReference) => (
        <Button
          className={`${navigationRowClass} grid-cols-reader-navigation-pages bg-transparent`}
          data-reader-inset-focus=""
          disabled={navigatingId !== undefined}
          key={pageReference.id}
          onClick={() => void onSelect(pageReference)}
          size={null}
          type="button"
          variant={null}
        >
          <span aria-hidden="true" className="inline-grid place-items-center text-reader-muted">
            <Hash className="size-icon-glyph-compact" />
          </span>
          <span className="min-w-0 wrap-anywhere">{pageReference.label}</span>
          {pageReference.id === navigatingId ? <span className="sr-only">Opening</span> : null}
        </Button>
      ))}
    </nav>
  );
}

function NavigationNoResults({
  children,
  onClearSearch,
}: {
  children: React.ReactNode;
  onClearSearch: () => void;
}) {
  return (
    <div className="flex min-h-reader-panel-message-min flex-col items-center justify-center gap-reader-panel-message-gap p-reader-panel-message text-center text-reader-muted">
      <p className="m-0 mt-reader-panel-gap font-app-display text-title text-reader-strong">
        {children}
      </p>
      <Button
        className="min-h-control-compact rounded-small border-0 bg-transparent px-reader-compact-gap py-0 text-caption-size text-reader-muted underline underline-offset-3 control-hover:bg-reader-surface control-hover:text-reader-strong focus-visible:bg-reader-surface focus-visible:text-reader-strong"
        onClick={onClearSearch}
        size={null}
        type="button"
        variant={null}
      >
        Clear search
      </Button>
    </div>
  );
}

function availableNavigationCollections(
  navigation: ReaderNavigationState,
): ReaderNavigationCollection[] {
  if (navigation.status !== "ready") return [];

  const collections: ReaderNavigationCollection[] = [];
  if (navigation.chapters.length > 0) collections.push("contents");
  if (navigation.landmarks.length > 0) collections.push("landmarks");
  if (navigation.pageReferences.length > 0) collections.push("pages");
  return collections;
}

function revealWithinScrollContainer(container: HTMLElement, target: HTMLElement): void {
  const containerBounds = container.getBoundingClientRect();
  const targetBounds = target.getBoundingClientRect();
  let nextScrollTop = container.scrollTop;

  if (targetBounds.top < containerBounds.top) {
    nextScrollTop -= containerBounds.top - targetBounds.top;
  } else if (targetBounds.bottom > containerBounds.bottom) {
    nextScrollTop += targetBounds.bottom - containerBounds.bottom;
  }

  container.scrollTop = Math.max(0, nextScrollTop);
}

function filterChapters(chapters: readonly ReaderChapter[], query: string): ReaderChapter[] {
  return chapters.filter((chapter) => matchesReaderNavigationSearch(chapter.label, query));
}

function filterPageReferences(
  pageReferences: readonly ReaderPageReference[],
  query: string,
): ReaderPageReference[] {
  return pageReferences.filter((pageReference) =>
    matchesReaderNavigationSearch(pageReference.label, query),
  );
}
