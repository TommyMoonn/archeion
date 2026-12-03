import { X } from "lucide-react";
import { useCallback, useId, useLayoutEffect, useRef, useState, type RefObject } from "react";

import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";
import { Alert } from "../../components/ui/alert";
import { focusElementIfRestorationOwned } from "../../utils/focusRestoration";
import { useTransientSurfaceOwnership } from "../../utils/transientSurfaceOwnership";
import type { DictionaryDefinitionEntry } from "../../types/dictionary";
import { placeReaderAnchoredPopover, readerViewportRect } from "./readerContentActionAnchor";
import {
  clientRectsEqual,
  type ClientRect,
  type HighlightPaletteAnchor,
} from "./readerHighlightPaletteAnchor";
import {
  readerLookupCloseClass,
  readerLookupFrameClass,
  readerLookupHeaderClass,
  readerLookupScrollClass,
} from "./readerLookupPopoverStyles";
import { trapReaderPopoverFocus } from "./readerPopoverFocus";
import { useReaderSideSurfaceDismiss } from "./readerSideSurfaceDismissal";
import type { ReaderDictionaryLookupState } from "./useReaderDictionaryLookup";

type ReaderDictionaryPopoverProps = Readonly<{
  anchor: HighlightPaletteAnchor;
  initialAnchorRect: ClientRect;
  onDismiss: () => void;
  onRetry: () => void;
  state: ReaderDictionaryLookupState;
  viewerRef: RefObject<HTMLElement | null>;
}>;

type DictionaryResultGroup = Readonly<{
  dictionaryId: string;
  dictionaryName: string;
  entries: readonly DictionaryDefinitionEntry[];
  sourceAttribution: string;
}>;

const DICTIONARY_POPOVER_PREFERENCES = {
  maxHeight: 520,
  width: 440,
} as const;

const dictionaryStatusClass =
  "m-0 flex min-h-reader-lookup-status flex-col items-center justify-center gap-reader-panel-edge text-center";

function groupDictionaryResults(
  entries: readonly DictionaryDefinitionEntry[],
): readonly DictionaryResultGroup[] {
  const groups = new Map<string, DictionaryDefinitionEntry[]>();
  for (const entry of entries) {
    const group = groups.get(entry.dictionaryId);
    if (group) group.push(entry);
    else groups.set(entry.dictionaryId, [entry]);
  }
  return [...groups.values()].map((group) => ({
    dictionaryId: group[0]!.dictionaryId,
    dictionaryName: group[0]!.dictionaryName,
    entries: group,
    sourceAttribution: group[0]!.sourceAttribution,
  }));
}

function normalizeDisplayHeadword(headword: string): string {
  return headword.toLowerCase();
}

export function ReaderDictionaryPopover({
  anchor,
  initialAnchorRect,
  onDismiss,
  onRetry,
  state,
  viewerRef,
}: ReaderDictionaryPopoverProps) {
  const titleId = useId();
  const popoverRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [anchorRect, setAnchorRect] = useState(initialAnchorRect);
  const [viewportRect, setViewportRect] = useState(() => readerViewportRect(null));
  const [size, setSize] = useState({ height: 260, width: 420 });

  const dismiss = useCallback(
    (restoreFocus = true) => {
      const closingSurface = popoverRef.current;
      const focusTarget = anchor.focusTarget;
      onDismiss();
      if (!restoreFocus || !focusTarget) return;
      window.requestAnimationFrame(() =>
        focusElementIfRestorationOwned(focusTarget, {
          closingSurface,
          invalidatedOrigin: closingSurface,
        }),
      );
    },
    [anchor.focusTarget, onDismiss],
  );
  const dismissal = useReaderSideSurfaceDismiss(
    (restoreFocus = true) => {
      dismiss(restoreFocus);
      return true;
    },
    true,
    "dictionary-definition",
  );

  useTransientSurfaceOwnership({
    closeOnModalOpen: !dismissal.readerOwned,
    dismissOnOutsidePointer: true,
    elementRef: popoverRef,
    kind: "popover",
    onDismiss: (reason) => (reason === "escape" ? dismissal.requestDismissal() : dismiss(false)),
    origin: anchor.focusTarget,
  });

  useLayoutEffect(() => {
    const popover = popoverRef.current;
    if (!popover) return;
    const measure = () => {
      const bounds = popover.getBoundingClientRect();
      if ([bounds.height, bounds.width].every(Number.isFinite)) {
        setSize((current) =>
          current.height === bounds.height && current.width === bounds.width
            ? current
            : { height: bounds.height, width: bounds.width },
        );
      }
    };
    let pendingFrame: number | null = null;
    const scheduleMeasure = () => {
      if (pendingFrame !== null) return;
      pendingFrame = window.requestAnimationFrame(() => {
        pendingFrame = null;
        measure();
      });
    };
    measure();
    const observer =
      typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(scheduleMeasure);
    observer?.observe(popover);
    return () => {
      if (pendingFrame !== null) window.cancelAnimationFrame(pendingFrame);
      observer?.disconnect();
    };
  }, [state]);

  useLayoutEffect(() => {
    const refresh = () => {
      const nextAnchor = anchor.resolveRect();
      if (!nextAnchor) {
        dismiss(false);
        return;
      }
      setAnchorRect((current) => (clientRectsEqual(current, nextAnchor) ? current : nextAnchor));
      const nextViewport = readerViewportRect(viewerRef.current);
      setViewportRect((current) =>
        clientRectsEqual(current, nextViewport) ? current : nextViewport,
      );
    };
    let pendingFrame: number | null = null;
    const scheduleRefresh = () => {
      if (pendingFrame !== null) return;
      pendingFrame = window.requestAnimationFrame(() => {
        pendingFrame = null;
        refresh();
      });
    };
    const sourceWindow = anchor.document.defaultView;
    refresh();
    const observer =
      typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(scheduleRefresh);
    if (viewerRef.current) observer?.observe(viewerRef.current);
    let frame = sourceWindow?.frameElement;
    while (frame) {
      observer?.observe(frame);
      frame = frame.ownerDocument.defaultView?.frameElement ?? null;
    }
    const onPageHide = () => dismiss(false);
    window.addEventListener("resize", scheduleRefresh);
    document.addEventListener("scroll", scheduleRefresh, true);
    anchor.document.addEventListener("scroll", scheduleRefresh, true);
    sourceWindow?.addEventListener("pagehide", onPageHide);
    return () => {
      if (pendingFrame !== null) window.cancelAnimationFrame(pendingFrame);
      observer?.disconnect();
      window.removeEventListener("resize", scheduleRefresh);
      document.removeEventListener("scroll", scheduleRefresh, true);
      anchor.document.removeEventListener("scroll", scheduleRefresh, true);
      sourceWindow?.removeEventListener("pagehide", onPageHide);
    };
  }, [anchor, dismiss, viewerRef]);

  useLayoutEffect(() => {
    const frame = window.requestAnimationFrame(() =>
      closeRef.current?.focus({ preventScroll: true }),
    );
    return () => window.cancelAnimationFrame(frame);
  }, []);

  const placement = placeReaderAnchoredPopover(
    anchorRect,
    viewportRect,
    size,
    DICTIONARY_POPOVER_PREFERENCES,
  );
  if (!placement || !state.selectedTerm || state.status === "idle") return null;
  const groups = groupDictionaryResults(state.results);

  return (
    <aside
      ref={popoverRef}
      aria-labelledby={titleId}
      className={readerLookupFrameClass}
      data-placement={placement.placement}
      data-reader-lookup
      data-reader-ignore-shortcuts
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => trapReaderPopoverFocus(event, popoverRef.current)}
      onPointerDown={(event) => event.stopPropagation()}
      role="dialog"
      style={{
        left: placement.left,
        maxHeight: placement.maxHeight,
        top: placement.top,
        width: placement.width,
      }}
    >
      <header
        className={`${readerLookupHeaderClass} min-h-reader-definition-header gap-reader-panel-edge py-reader-panel-block pr-reader-panel-block pl-reader-inset`}
      >
        <div className="min-w-0">
          <span className="text-caption-size text-reader-muted">Definition</span>
          <h2
            className="m-0 wrap-anywhere font-app-display text-section-title leading-control-label font-regular tracking-normal text-reader-strong"
            id={titleId}
          >
            {state.selectedTerm}
          </h2>
        </div>
        <IconButton
          className={`flex-none *:text-caption-size *:text-reader-muted ${readerLookupCloseClass}`}
          label="Close definition"
          onClick={() => dismissal.requestDismissal()}
          ref={closeRef}
          size="compact"
        >
          <X aria-hidden="true" />
        </IconButton>
      </header>
      <div
        aria-busy={state.status === "looking-up" || undefined}
        aria-label="Dictionary definitions"
        className={`${readerLookupScrollClass} flex-auto pb-reader-float-inset scrollbar-gutter-stable keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:-outline-offset-2 keyboard-navigation:focus-visible:outline-reader-focus`}
        data-reader-inset-focus
        role="region"
        tabIndex={0}
      >
        {state.status === "looking-up" ? (
          <p className={`${dictionaryStatusClass} text-reader-muted`} role="status">
            Looking up definition…
          </p>
        ) : null}
        {state.status === "no-results" ? (
          <p className={`${dictionaryStatusClass} text-reader-muted`} role="status">
            No definitions found.
          </p>
        ) : null}
        {state.status === "error" ? (
          <Alert
            className={`${dictionaryStatusClass} wrap-normal text-reader-lookup-error`}
            data-tone="error"
          >
            <p className="m-0">{state.error ?? "The definition could not be loaded."}</p>
            <Button onClick={onRetry} size="compact" variant="secondary">
              Try again
            </Button>
          </Alert>
        ) : null}
        {state.status === "ready"
          ? groups.map((group) => (
              <section
                className="border-0 not-first:mt-reader-definition-group-gap not-first:border-t not-first:border-solid not-first:border-t-reader-line not-first:pt-reader-definition-group-pad"
                key={group.dictionaryId}
              >
                <header className="mb-reader-compact-gap min-w-0">
                  <h3
                    className="m-0 truncate text-meta font-semibold text-reader-strong"
                    title={group.dictionaryName}
                  >
                    {group.dictionaryName}
                  </h3>
                </header>
                {group.entries.map((entry, entryIndex) => {
                  const previousEntry = group.entries[entryIndex - 1];
                  const showHeadword =
                    !previousEntry ||
                    normalizeDisplayHeadword(previousEntry.displayHeadword) !==
                      normalizeDisplayHeadword(entry.displayHeadword);
                  return (
                    <article
                      className="not-first-of-type:mt-reader-compact-gap"
                      key={`${entry.displayHeadword}:${entryIndex}`}
                    >
                      {showHeadword ? (
                        <h4 className="m-0 mb-reader-definition-heading-gap font-app-display text-body-only font-semibold text-reader-strong">
                          {entry.displayHeadword}
                        </h4>
                      ) : null}
                      {entry.definitionTextBlocks.map((block, blockIndex) => (
                        <p
                          className="m-0 wrap-anywhere whitespace-pre-wrap font-interface text-body-only leading-reader-definition-copy [&+p]:mt-reader-definition-paragraph"
                          key={blockIndex}
                        >
                          {block}
                        </p>
                      ))}
                    </article>
                  );
                })}
                <p
                  className="m-0 mt-reader-panel-edge truncate text-caption text-reader-muted"
                  title={`Source ${group.sourceAttribution}`}
                >
                  <span className="font-semibold">Source</span> {group.sourceAttribution}
                </p>
              </section>
            ))
          : null}
        {state.status === "ready" && state.truncated ? (
          <p className="m-0 mt-reader-float-inset text-caption-size text-reader-muted">
            Additional definitions were omitted to keep this lookup responsive.
          </p>
        ) : null}
      </div>
    </aside>
  );
}
