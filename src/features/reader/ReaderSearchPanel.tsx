import { ChevronDown, ChevronUp, Search } from "lucide-react";
import { useLayoutEffect, useRef, type KeyboardEvent, type RefObject } from "react";

import { Button } from "../../components/Button";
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

    const activeRow = [...viewport.querySelectorAll<HTMLElement>(".reader-search__result")].find(
      (row) => row.dataset.resultId === activeResultId,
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
      className="reader-search"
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
      <div className="reader-search__controls">
        <Input
          className="reader-search__input"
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

      <div className="reader-search__body" ref={resultsViewportRef}>
        {state.status === "idle" && !state.query.trim() ? (
          <div className="reader-search__empty">
            <Search aria-hidden="true" size={28} strokeWidth={1.5} />
            <p>Search this book</p>
            <span>Enter a word or phrase to find it in the active EPUB.</span>
          </div>
        ) : null}

        {state.status === "searching" ? <SearchLoadingState /> : null}

        {state.status === "ready" && state.results.length === 0 ? (
          <div className="reader-search__empty">
            <p>No matches found</p>
            <span>Try a different word or phrase.</span>
          </div>
        ) : null}

        {state.status === "error" ? (
          <div className="reader-search__empty" role="alert">
            <p>Search could not be completed</p>
            <span>You can edit the query or try the current search again.</span>
            <Button onClick={() => onQueryChange(state.query)} size="standard" variant="secondary">
              Try again
            </Button>
          </div>
        ) : null}

        {hasResults ? (
          <ol aria-label="Search results" className="reader-search__results">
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
    <p aria-live="polite" className="reader-search__status" role="status">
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
    <li
      className="reader-search__result"
      data-active={active || undefined}
      data-result-id={result.id}
    >
      <button aria-current={active ? "true" : undefined} onClick={onActivate} type="button">
        <span className="reader-search__result-meta">
          {result.chapterLabel ?? `Section ${result.position.spineIndex + 1}`}
        </span>
        <SearchResultExcerpt result={result} />
        {active ? <span className="sr-only">Active result</span> : null}
      </button>
    </li>
  );
}

function SearchResultExcerpt({ result }: { result: ReaderPublicationSearchResult }) {
  const { end, start } = result.excerptMatch;

  return (
    <span className="reader-search__result-excerpt">
      {result.excerpt.slice(0, start)}
      <mark className="reader-search__result-match">{result.excerpt.slice(start, end)}</mark>
      {result.excerpt.slice(end)}
    </span>
  );
}

function SearchLoadingState() {
  return (
    <div aria-hidden="true" className="reader-search__loading">
      <span />
      <span />
      <span />
    </div>
  );
}
