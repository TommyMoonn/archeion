import { useArchivePresentation } from "../../app/archivePresentation";
import { CollectionLoading } from "../../components/CollectionLoading";
import { BookOpenText, FolderOpen, Heart, Plus } from "lucide-react";
import {
  Suspense,
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  type ComponentProps,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  type RefObject,
} from "react";

import { Button } from "../../components/Button";
import { ContextMenuSurface, type ContextMenuAction } from "../../components/ContextMenu";
import {
  openContextMenuFromPointer,
  useContextMenuController,
} from "../../components/contextMenuController";
import { EmptyState } from "../../components/EmptyState";
import { PageShell } from "../../components/PageShell";
import type { LibrarySnapshotBook } from "../../storage/LibraryStorage";
import {
  isLibraryIntegrityLocation,
  type CollectionCardSize,
  type LibraryLocation,
  type LibraryView,
} from "../../types/library";
import { FolderBrowser } from "../folders/FolderBrowser";
import { ariaKeyShortcut, commandDefinitions } from "../commands/commandBindings";
import { useQuickActions, useRegisterQuickActions } from "../quick-actions/QuickActionsContext";
import { UpdateToast } from "../updates/UpdateToast";
import type { QuickActionRegistration } from "../quick-actions/quickActions";
import { BookGrid } from "./BookGrid";
import { BookList } from "./BookList";
import { ContinueReading } from "./ContinueReading";
import { LibraryFeedbackStack } from "./LibraryFeedbackStack";
import { LibrarySelectionBar } from "./LibrarySelectionBar";
import { LibrarySidebar } from "./LibrarySidebar";
import {
  LibraryTitlebarComposition,
  type LibraryTitlebarCompositionHandle,
} from "./LibraryTitlebarComposition";
import { LibraryToolbar } from "./LibraryToolbar";
import {
  IntegrityViewFallback,
  SeriesOverviewFallback,
  SeriesDetailFallback,
} from "./LibrarySecondaryViewFallback";
import {
  LibraryDuplicatesView,
  LibraryEpubIssuesView,
  SeriesDetail,
  SeriesOverview,
} from "./libraryLazySurfaces";
import { useBookCollectionFocusPreservation } from "./useBookCollectionFocusPreservation";
import { librarySidebarToggleLabel, useLibrarySidebarState } from "./useLibrarySidebarState";
import { libraryLocationKey } from "./useLibraryWorkspaceNavigation";
import type { LibraryReturnFocusRequest } from "./useLibraryWorkspaceNavigation";

type LibrarySurfaceState = "empty" | "filter-empty" | "loading" | "results" | "search-empty";

function getLibrarySurfaceState(
  books: readonly LibrarySnapshotBook[] | undefined,
  debouncedQuery: string,
  hasFilters: boolean,
  visibleBooks: readonly LibrarySnapshotBook[],
): LibrarySurfaceState {
  if (books === undefined) return "loading";
  if (visibleBooks.length > 0) return "results";
  if (debouncedQuery) return "search-empty";
  return hasFilters ? "filter-empty" : "empty";
}

type SharedBookCollectionProps = Omit<
  ComponentProps<typeof BookGrid>,
  "books" | "cardSize" | "returnFocusRequest" | "selectedBookIds" | "selectionMode"
> & {
  selectedBookIds: ReadonlySet<string>;
  selectionMode: boolean;
};

type LibraryWorkspaceSurfaceProps = {
  detailsPanel?: ReactNode;
  bookCardSize: CollectionCardSize;
  bookFocusFallbackRef: RefObject<HTMLElement | null>;
  books: readonly LibrarySnapshotBook[] | undefined;
  bookCollectionProps: SharedBookCollectionProps;
  continuePreview: readonly LibrarySnapshotBook[];
  debouncedQuery: string;
  duplicatesViewProps: ComponentProps<typeof LibraryDuplicatesView>;
  epubIssuesViewProps: ComponentProps<typeof LibraryEpubIssuesView>;
  emptyState: { title: string; description: string };
  feedbackProps: ComponentProps<typeof LibraryFeedbackStack>;
  folderBrowserProps: ComponentProps<typeof FolderBrowser>;
  hasFilters: boolean;
  importDropTarget: NonNullable<ComponentProps<typeof PageShell>["importDropTarget"]>;
  loadFailed: boolean;
  location: LibraryLocation;
  mainRef: RefObject<HTMLElement | null>;
  focusOwnershipKey: string;
  onMountedReturnSurfaceReady: (surfaceKey: string) => void;
  returnFocusRequest: LibraryReturnFocusRequest | null;
  onClearFilters: () => void;
  onClearLibrarySearch: () => void;
  selectionBarProps: ComponentProps<typeof LibrarySelectionBar> | null;
  seriesDetailProps: ComponentProps<typeof SeriesDetail>;
  seriesOverviewProps: ComponentProps<typeof SeriesOverview>;
  showContinueReading: boolean;
  sidebarProps: Omit<
    ComponentProps<typeof LibrarySidebar>,
    | "collapsed"
    | "expandedContentRef"
    | "navigationRef"
    | "resizable"
    | "width"
    | "onWidthChange"
    | "onWidthCommit"
  >;
  toolbarProps: ComponentProps<typeof LibraryToolbar>;
  view: LibraryView;
  visibleBooks: readonly LibrarySnapshotBook[];
};

export function LibraryWorkspaceSurface({
  detailsPanel,
  bookCardSize,
  bookFocusFallbackRef,
  books,
  bookCollectionProps,
  continuePreview,
  debouncedQuery,
  duplicatesViewProps,
  epubIssuesViewProps,
  emptyState,
  feedbackProps,
  folderBrowserProps,
  hasFilters,
  importDropTarget,
  loadFailed,
  location,
  mainRef,
  focusOwnershipKey,
  onMountedReturnSurfaceReady,
  returnFocusRequest,
  onClearFilters,
  onClearLibrarySearch,
  selectionBarProps,
  seriesDetailProps,
  seriesOverviewProps,
  showContinueReading,
  sidebarProps,
  toolbarProps,
  view,
  visibleBooks,
}: LibraryWorkspaceSurfaceProps) {
  const publishInitialDestination = useArchivePresentation()?.publishInitialDestination;
  const sidebarState = useLibrarySidebarState();
  const expandedSidebarContentRef = useRef<HTMLDivElement>(null);
  const sidebarNavigationRef = useRef<HTMLElement>(null);
  const titlebarCompositionRef = useRef<LibraryTitlebarCompositionHandle>(null);
  const { getCommandBinding } = useQuickActions();
  const sidebarCommandScope = location.type === "folders" ? "folders" : "library";
  const sidebarToggleCommand = useMemo<QuickActionRegistration>(
    () => ({
      ...commandDefinitions.toggleSidebar,
      availability: sidebarState.collapseAvailable
        ? { available: true }
        : {
            available: false,
            reason: "Sidebar collapse is unavailable in the constrained navigation layout.",
          },
      execute: () => titlebarCompositionRef.current?.toggleSidebar(),
      label: librarySidebarToggleLabel(sidebarState.collapsed),
      scope: sidebarCommandScope,
    }),
    [sidebarCommandScope, sidebarState.collapseAvailable, sidebarState.collapsed],
  );
  useRegisterQuickActions("library-sidebar", [sidebarToggleCommand]);
  const surfaceState = getLibrarySurfaceState(books, debouncedQuery, hasFilters, visibleBooks);
  const surfaceKey = `${focusOwnershipKey}:${view}`;
  const bookCollectionRootRef = useRef<HTMLDivElement>(null);
  const bookSurfaceActive =
    !isLibraryIntegrityLocation(location) &&
    location.type !== "folders" &&
    location.type !== "series" &&
    location.type !== "series-detail";
  useLayoutEffect(() => {
    if (loadFailed || bookSurfaceActive || location.type === "folders")
      publishInitialDestination?.();
  }, [bookSurfaceActive, loadFailed, location.type, publishInitialDestination]);
  const bookFocusRevision = useMemo(
    () => `${surfaceKey}:${bookCardSize}:${visibleBooks.map((book) => book.id).join("\u001f")}`,
    [bookCardSize, surfaceKey, visibleBooks],
  );
  const preservedBookFocusRequest = useBookCollectionFocusPreservation({
    active: bookSurfaceActive,
    books: visibleBooks,
    collectionRootRef: bookCollectionRootRef,
    fallbackRef: bookFocusFallbackRef,
    ownerKey: focusOwnershipKey,
    revision: bookFocusRevision,
    suspended: Boolean(returnFocusRequest),
  });
  const effectiveReturnFocusRequest = returnFocusRequest ?? preservedBookFocusRequest;
  const libraryBackgroundMenu = useContextMenuController();
  const libraryBackgroundActions = useMemo<ContextMenuAction[]>(
    () => [
      {
        disabled: toolbarProps.isImporting,
        disabledReason: toolbarProps.isImporting
          ? "Wait for the current EPUB import to finish."
          : undefined,
        icon: <Plus aria-hidden="true" />,
        id: "add-epub",
        label: "Add EPUB",
        onSelect: toolbarProps.onOpenAddEpub,
      },
    ],
    [toolbarProps.isImporting, toolbarProps.onOpenAddEpub],
  );
  const handleLibraryBackgroundContextMenu = useCallback(
    (event: ReactMouseEvent<HTMLDivElement>) => {
      const target = event.target;
      if (
        target instanceof Element &&
        target.closest("button, a, input, textarea, select, [role='menu']")
      ) {
        return;
      }
      openContextMenuFromPointer(libraryBackgroundMenu, event, null);
    },
    [libraryBackgroundMenu],
  );

  return (
    <PageShell
      detailsPanel={detailsPanel}
      notice={<UpdateToast />}
      importDropTarget={importDropTarget}
      mainRef={mainRef}
      mainTargetAvailable={!publishInitialDestination}
      sidebar={
        <>
          <LibraryTitlebarComposition
            collapseAvailable={sidebarState.collapseAvailable}
            collapsed={sidebarState.collapsed}
            expandedSidebarContentRef={expandedSidebarContentRef}
            sidebarNavigationRef={sidebarNavigationRef}
            onCollapsedChange={sidebarState.setCollapsed}
            ref={titlebarCompositionRef}
            sidebarToggleAriaKeyShortcuts={ariaKeyShortcut(
              getCommandBinding(commandDefinitions.toggleSidebar.id),
            )}
          />
          <LibrarySidebar
            {...sidebarProps}
            collapsed={sidebarState.collapsed}
            expandedContentRef={expandedSidebarContentRef}
            resizable={sidebarState.collapseAvailable}
            width={sidebarState.width}
            onWidthChange={sidebarState.setWidth}
            onWidthCommit={sidebarState.commitWidth}
            navigationRef={sidebarNavigationRef}
          />
        </>
      }
      sidebarCollapsed={sidebarState.collapsed}
    >
      {loadFailed ? (
        <div className="grid min-h-collection-workspace-height place-items-center">
          <EmptyState
            role="alert"
            title="The active archive could not be loaded."
            description="Scan the archive again to retry."
            action={
              <Button onClick={() => void toolbarProps.onRescan()} variant="secondary">
                Try again
              </Button>
            }
          />
        </div>
      ) : location.type === "folders" ? (
        <FolderBrowser {...folderBrowserProps} />
      ) : location.type === "series" ? (
        <Suspense
          fallback={
            publishInitialDestination ? null : <SeriesOverviewFallback {...seriesOverviewProps} />
          }
        >
          <MountedReaderReturnSurface
            key={libraryLocationKey(location)}
            onReady={onMountedReturnSurfaceReady}
            onInitialReady={publishInitialDestination}
            surfaceKey={libraryLocationKey(location)}
          >
            <SeriesOverview {...seriesOverviewProps} />
          </MountedReaderReturnSurface>
        </Suspense>
      ) : location.type === "series-detail" ? (
        <Suspense
          fallback={
            publishInitialDestination ? null : <SeriesDetailFallback {...seriesDetailProps} />
          }
        >
          <MountedReaderReturnSurface
            key={libraryLocationKey(location)}
            onReady={onMountedReturnSurfaceReady}
            onInitialReady={publishInitialDestination}
            surfaceKey={libraryLocationKey(location)}
          >
            <SeriesDetail {...seriesDetailProps} />
          </MountedReaderReturnSurface>
        </Suspense>
      ) : location.type === "duplicates" ? (
        <Suspense
          fallback={
            publishInitialDestination ? null : (
              <IntegrityViewFallback
                kind="duplicates"
                refreshing={false}
                onRefresh={duplicatesViewProps.onRefresh}
              />
            )
          }
        >
          <MountedReaderReturnSurface
            key={libraryLocationKey(location)}
            onReady={onMountedReturnSurfaceReady}
            onInitialReady={publishInitialDestination}
            ready={
              duplicatesViewProps.state.snapshot !== null ||
              duplicatesViewProps.state.status === "error"
            }
            surfaceKey={libraryLocationKey(location)}
          >
            <LibraryDuplicatesView {...duplicatesViewProps} />
          </MountedReaderReturnSurface>
        </Suspense>
      ) : location.type === "epub-issues" ? (
        <Suspense
          fallback={
            publishInitialDestination ? null : (
              <IntegrityViewFallback
                kind="epub-issues"
                refreshing={false}
                onRefresh={epubIssuesViewProps.onRefresh}
              />
            )
          }
        >
          <MountedReaderReturnSurface
            key={libraryLocationKey(location)}
            onReady={onMountedReturnSurfaceReady}
            onInitialReady={publishInitialDestination}
            ready={
              epubIssuesViewProps.state.snapshot !== null ||
              epubIssuesViewProps.state.status === "error"
            }
            surfaceKey={libraryLocationKey(location)}
          >
            <LibraryEpubIssuesView {...epubIssuesViewProps} />
          </MountedReaderReturnSurface>
        </Suspense>
      ) : (
        <>
          <LibraryToolbar {...toolbarProps} selectionBarProps={selectionBarProps} />
          <div
            aria-busy={surfaceState === "loading" || undefined}
            ref={bookCollectionRootRef}
            className="collection-content library-content library-content--books grid content-start min-h-collection-workspace-height max-w-collection-workspace mx-auto gap-y-collection-content pt-collection-content pb-0 data-[surface-state=empty]:pt-0 data-[surface-state=filter-empty]:pt-0 data-[surface-state=loading]:pt-0 data-[surface-state=search-empty]:pt-0 page-short:min-h-collection-workspace-height-short page-narrow:min-h-collection-workspace-height-narrow"
            data-surface-state={surfaceState}
            onAnimationEnd={(event) => {
              if (
                event.target === event.currentTarget &&
                event.animationName === "app-motion-view-content-in"
              ) {
                // This keyed DOM owner enters once, even when its result state changes.
                event.currentTarget.dataset.entranceComplete = "true";
              }
            }}
            onContextMenu={
              location.type === "library" ? handleLibraryBackgroundContextMenu : undefined
            }
            key={surfaceKey}
          >
            {location.type === "library" &&
            !toolbarProps.query &&
            !hasFilters &&
            showContinueReading ? (
              <ContinueReading books={continuePreview} onContinue={bookCollectionProps.onRead} />
            ) : null}
            {surfaceState !== "results" ? (
              <div className="collection-content__state grid place-items-center min-h-inherit [&>.empty-state]:m-0 [&>.collection-content\_\_loading]:m-0">
                {surfaceState === "loading" ? (
                  <CollectionLoading message="Loading library" />
                ) : surfaceState === "filter-empty" ? (
                  <EmptyState
                    action={
                      <Button
                        className="control-enabled:cursor-pointer"
                        variant="secondary"
                        onClick={onClearFilters}
                      >
                        Clear filters
                      </Button>
                    }
                    description="Remove one or more filters to broaden this view."
                    title="No matching books"
                  />
                ) : surfaceState === "empty" ? (
                  <EmptyState
                    description={emptyState.description}
                    icon={
                      location.type === "favorites" ? (
                        <Heart strokeWidth={1.5} />
                      ) : location.type === "folder" ? (
                        <FolderOpen strokeWidth={1.5} />
                      ) : (
                        <BookOpenText strokeWidth={1.5} />
                      )
                    }
                    title={emptyState.title}
                  />
                ) : (
                  <EmptyState
                    action={
                      <Button
                        className="control-enabled:cursor-pointer"
                        variant="secondary"
                        onClick={onClearLibrarySearch}
                      >
                        Clear search
                      </Button>
                    }
                    description="Try another title, author, or folder name."
                    title="No search results"
                  />
                )}
              </div>
            ) : null}
            {view === "grid" ? (
              <BookGrid
                key="books"
                books={visibleBooks}
                cardSize={bookCardSize}
                returnFocusRequest={effectiveReturnFocusRequest}
                {...bookCollectionProps}
              />
            ) : (
              <BookList
                key="books"
                books={visibleBooks}
                returnFocusRequest={effectiveReturnFocusRequest}
                {...bookCollectionProps}
              />
            )}
          </div>
        </>
      )}

      <LibraryFeedbackStack {...feedbackProps} />
      <ContextMenuSurface
        actions={libraryBackgroundActions}
        ariaLabel="Library actions"
        controller={libraryBackgroundMenu}
        dismissKey={`${focusOwnershipKey}:${libraryLocationKey(location)}`}
      />
    </PageShell>
  );
}

function MountedReaderReturnSurface({
  children,
  onReady,
  onInitialReady,
  ready = true,
  surfaceKey,
}: {
  children: ReactNode;
  onReady: (surfaceKey: string) => void;
  onInitialReady?: () => void;
  ready?: boolean;
  surfaceKey: string;
}) {
  useLayoutEffect(() => {
    if (ready) onReady(surfaceKey);
  }, [onReady, ready, surfaceKey]);
  useLayoutEffect(() => {
    if (ready) onInitialReady?.();
  }, [onInitialReady, ready]);
  return children;
}
