import { ChevronDown, ChevronUp, Search } from "lucide-react";
import { useLayoutEffect, useRef, type KeyboardEvent, type RefObject } from "react";

import { Button } from "../../components/Button";
import { Button as UiButton } from "../../components/ui/button";
import { Skeleton } from "../../components/ui/skeleton";
import { IconButton } from "../../components/IconButton";
import { Input } from "../../components/Input";
import type { ReaderPublicationSearchResult } from "./readerPublicationSearch";
import type { ReaderPublicationSearchControllerState } from "./useReaderPublicationSearch";
import { ReaderSidePanel } from "./ReaderSidePanel";
import { useReaderPanelFocus } from "./useReaderPanelFocus";

type ReaderSearchPanelProps = {
  inputRef?: RefObject<HTMLInputElement | null>;
  onActivateResult: (resultId: string) => Promise<boolean>;
  onClose: () => void;
  onNextResult: () => Promise<boolean>;
  onPreviousResult: () => Promise<boolean>;
  onQueryChange: (query: string) => void;
  state: ReaderPublicationSearchControllerState;
};

export function ReaderSearchPanel({
  inputRef,
  onActivateResult,
  onClose,
  onNextResult,
  onPreviousResult,
  onQueryChange,
  state,
}: ReaderSearchPanelProps) {
  const panelRef = useRef<HTMLElement>(null);
  const localInputRef = useRef<HTMLInputElement>(null);
  const resultsViewportRef = useRef<HTMLDivElement>(null);
  const queryInputRef = inputRef ?? localInputRef;
  const hasResults = state.status === "ready" && state.results.length > 0;
  const focusInitialTarget = useReaderPanelFocus();

  useLayoutEffect(() => {
    focusInitialTarget(queryInputRef.current ?? panelRef.current);
  }, [focusInitialTarget, queryInputRef]);

  useLayoutEffect(() => {
    const activeResultId = state.selectedResult?.id;
    const viewport = resultsViewportRef.current;
    if (!activeResultId || !viewport) return;

    const activeRow = viewport.querySelector<HTMLElement>(
      "[data-reader-search-result]:has(> button[aria-current=true])",
    );
    if (!activeRow) return;

    const viewportRect = viewport.getBoundingClientRect();
    const rowRect = activeRow.getBoundingClientRect();
    if (rowRect.top < viewportRect.top) {
      viewport.scrollTop += rowRect.top - viewportRect.top;
    } else if (rowRect.bottom > viewportRect.bottom) {
      viewport.scrollTop += rowRect.bottom - viewportRect.bottom;
    }
  }, [state.selectedResult?.id]);

  function handleQueryKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (
      event.key !== "Enter" ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.nativeEvent.isComposing ||
      !hasResults
    ) {
      return;
    }

    event.preventDefault();
    if (event.shiftKey) void onPreviousResult();
    else void onNextResult();
  }

  return (
    <ReaderSidePanel
      accessibleLabel="Find in book"
      ariaBusy={state.status === "searching"}
      wide
      closeLabel="Close Find in Book"
      eyebrow="Search"
      headerActions={
        <>
          <IconButton
            disabled={!hasResults}
            disabledReason="No search result to navigate"
            label="Previous match"
            onClick={() => void onPreviousResult()}
            size="compact"
            tooltip={hasResults ? "Previous match" : "No search result to navigate"}
          >
            <ChevronUp aria-hidden="true" />
          </IconButton>
          <IconButton
            disabled={!hasResults}
            disabledReason="No search result to navigate"
            label="Next match"
            onClick={() => void onNextResult()}
            size="compact"
            tooltip={hasResults ? "Next match" : "No search result to navigate"}
          >
            <ChevronDown aria-hidden="true" />
          </IconButton>
        </>
      }
      id="reader-find-in-book"
      ignoreReaderShortcuts
      onClose={onClose}
      ref={panelRef}
      tabIndex={-1}
      title="Find in Book"
    >
      <div className="grid flex-none gap-reader-panel-block border-0 border-b border-solid border-reader-line px-reader-panel-inset pt-reader-panel-edge pb-reader-compact-gap">
        <Input
          className="w-full border-reader-line bg-reader-surface text-reader-muted focus-within:border-reader-search-field-focus-line focus-within:bg-reader-field-focus [&_[data-slot=input-group-control]]:text-reader-strong [&_[data-slot=input-group-control]]:placeholder:text-reader-muted"
          icon={<Search aria-hidden="true" />}
          label="Find text in book"
          onChange={(event) => onQueryChange(event.currentTarget.value)}
          onKeyDown={handleQueryKeyDown}
          placeholder="Find text in book"
          ref={queryInputRef}
          size="standard"
          type="search"
          value={state.query}
        />
        <SearchStatus state={state} />
      </div>

      <div
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-reader-compact-gap pt-reader-panel-block pb-reader-float-inset scrollbar-gutter-stable"
        data-reader-search-scroll=""
        ref={resultsViewportRef}
      >
        {state.status === "idle" && !state.query.trim() ? (
          <SearchMessage
            title="Search this book"
            description="Enter a word or phrase to find it in the active EPUB."
            icon={
              <Search
                aria-hidden="true"
                className="size-reader-panel-message-icon"
                strokeWidth={1.5}
              />
            }
          />
        ) : null}

        {state.status === "searching" ? <SearchLoadingState /> : null}

        {state.status === "ready" && state.results.length === 0 ? (
          <SearchMessage title="No matches found" description="Try a different word or phrase." />
        ) : null}

        {state.status === "error" ? (
          <SearchMessage
            title="Search could not be completed"
            description="You can edit the query or try the current search again."
            role="alert"
          >
            <Button
              className="[&>[data-slot=button-label]]:text-caption-size [&>[data-slot=button-label]]:leading-reader-panel-copy"
              onClick={() => onQueryChange(state.query)}
              size="standard"
              variant="secondary"
            >
              Try again
            </Button>
          </SearchMessage>
        ) : null}

        {hasResults ? (
          <ol
            aria-label="Search results"
            className="m-0 grid list-none gap-reader-panel-row-gap p-0"
          >
            {state.results.map((result) => (
              <SearchResult
                active={state.selectedResult?.id === result.id}
                key={result.id}
                onActivate={() => void onActivateResult(result.id)}
                result={result}
              />
            ))}
          </ol>
        ) : null}
      </div>
    </ReaderSidePanel>
  );
}

function SearchStatus({ state }: { state: ReaderPublicationSearchControllerState }) {
  let text = "";
  if (state.status === "searching") {
    text = "Searching…";
  } else if (state.status === "ready") {
    const noun = state.results.length === 1 ? "match" : "matches";
    const activeIndex = state.selectedResult
      ? state.results.findIndex((result) => result.id === state.selectedResult?.id)
      : -1;
    const orientation =
      activeIndex >= 0
        ? `${activeIndex + 1} of ${state.results.length} ${noun}`
        : `${state.results.length} ${noun}`;
    text = state.truncated ? `${orientation} shown · More matches available` : orientation;
  } else if (state.status === "error") {
    text = "Search unavailable";
  }

  return (
    <p
      aria-live="polite"
      className="m-0 min-h-reader-float-inset text-caption text-reader-muted"
      role="status"
    >
      {text}
    </p>
  );
}

function SearchResult({
  active,
  onActivate,
  result,
}: {
  active: boolean;
  onActivate: () => void;
  result: ReaderPublicationSearchResult;
}) {
  return (
    <li className="min-w-0" data-reader-search-result="">
      <UiButton
        aria-current={active ? "true" : undefined}
        className={`grid w-full min-w-0 gap-reader-panel-row-gap px-reader-panel-edge py-reader-search-result-block text-start transition-select keyboard-navigation:focus-visible:border-reader-search-result-line keyboard-navigation:focus-visible:bg-reader-search-result-focus keyboard-navigation:focus-visible:text-reader-strong keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:-outline-offset-2 ${active ? "border-reader-search-result-line bg-reader-search-result-active text-reader-strong" : "border-transparent bg-reader-search-result text-reader-text control-hover:bg-reader-search-result-hover control-hover:text-reader-strong"}`}
        data-reader-inset-focus=""
        onClick={onActivate}
        size={null}
        type="button"
        variant={null}
      >
        <span className="truncate text-caption-size font-semibold text-reader-muted">
          {result.chapterLabel ?? `Section ${result.position.spineIndex + 1}`}
        </span>
        <SearchResultExcerpt result={result} />
        {active ? <span className="sr-only">Active result</span> : null}
      </UiButton>
    </li>
  );
}

function SearchResultExcerpt({ result }: { result: ReaderPublicationSearchResult }) {
  const { end, start } = result.excerptMatch;

  return (
    <span className="line-clamp-3 wrap-anywhere text-meta-only leading-reader-panel-copy">
      {result.excerpt.slice(0, start)}
      <mark
        className="rounded-reader-search-mark bg-reader-search-mark font-semibold text-reader-strong inset-shadow-reader-search-mark"
        data-reader-search-match=""
      >
        {result.excerpt.slice(start, end)}
      </mark>
      {result.excerpt.slice(end)}
    </span>
  );
}

function SearchMessage({
  children,
  description,
  icon,
  role,
  title,
}: {
  children?: React.ReactNode;
  description: string;
  icon?: React.ReactNode;
  role?: "alert";
  title: string;
}) {
  return (
    <div
      className="flex min-h-reader-panel-message-min flex-col items-center justify-center gap-reader-panel-block p-reader-panel-message text-center text-reader-muted"
      role={role}
    >
      {icon}
      <p className="m-0 mt-reader-panel-gap font-app-display text-title text-reader-strong">
        {title}
      </p>
      <span className="max-w-reader-search-message text-caption-size leading-reader-panel-copy">
        {description}
      </span>
      {children}
    </div>
  );
}

function SearchLoadingState() {
  return (
    <div
      aria-hidden="true"
      className="grid gap-reader-panel-block py-reader-panel-gap"
      data-reader-search-loading=""
    >
      {[0, 1, 2].map((row) => (
        <Skeleton
          className="h-reader-search-skeleton bg-reader-surface reader-panel-sheen app-motion:animate-loading-sheen"
          key={row}
        />
      ))}
    </div>
  );
}
