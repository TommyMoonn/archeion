import { X } from "lucide-react";
import { createElement, useLayoutEffect, useRef, useState, type ReactNode } from "react";

import { IconButton } from "../../components/IconButton";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { useTransientSurfaceOwnership } from "../../utils/transientSurfaceOwnership";
import type { EpubContentAction } from "./epubContentActions";
import type { EpubFootnoteNode, ResolvedEpubFootnote } from "./epubFootnoteResolver";
import { placeReaderFootnote, type ReaderFootnotePlacement } from "./readerContentActionAnchor";
import type { ClientRect } from "./readerHighlightPaletteAnchor";
import {
  readerLookupCloseClass,
  readerLookupFrameClass,
  readerLookupHeaderClass,
  readerLookupScrollClass,
} from "./readerLookupPopoverStyles";
import { trapReaderPopoverFocus } from "./readerPopoverFocus";
import { useReaderSideSurfaceDismiss } from "./readerSideSurfaceDismissal";

type ReaderFootnotePopoverProps = {
  anchorRect: ClientRect;
  content?: ResolvedEpubFootnote;
  message?: string;
  onAction: (action: Exclude<EpubContentAction, { kind: "unsupported" }>) => void;
  onDismiss: (restoreFocus?: boolean) => void;
  viewportRect: ClientRect;
};

export function ReaderFootnotePopover({
  anchorRect,
  content,
  message,
  onAction,
  onDismiss,
  viewportRect,
}: ReaderFootnotePopoverProps) {
  const popoverRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [size, setSize] = useState({ height: 180, width: 360 });
  const dismissal = useReaderSideSurfaceDismiss(
    (restoreFocus = true) => {
      onDismiss(restoreFocus);
      return true;
    },
    true,
    "footnote",
  );

  useTransientSurfaceOwnership({
    closeOnModalOpen: !dismissal.readerOwned,
    dismissOnOutsidePointer: true,
    elementRef: popoverRef,
    kind: "popover",
    onDismiss: (reason) => (reason === "escape" ? dismissal.requestDismissal() : onDismiss(false)),
  });

  useLayoutEffect(() => {
    const popover = popoverRef.current;
    if (!popover) return;
    const measure = () => {
      const bounds = popover.getBoundingClientRect();
      setSize({ height: bounds.height, width: bounds.width });
    };
    measure();
    const observer =
      typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(measure);
    observer?.observe(popover);
    return () => observer?.disconnect();
  }, [content, message]);

  useLayoutEffect(() => {
    const frame = window.requestAnimationFrame(() =>
      closeRef.current?.focus({ preventScroll: true }),
    );
    return () => window.cancelAnimationFrame(frame);
  }, []);

  const placement = placeReaderFootnote(anchorRect, viewportRect, size);
  if (!placement) return null;

  return (
    <aside
      ref={popoverRef}
      aria-label="Footnote"
      className={`${readerLookupFrameClass} max-h-reader-footnote-height w-reader-footnote-width reader-footnote-narrow:max-h-reader-footnote-narrow-height reader-footnote-narrow:w-reader-footnote-narrow-width`}
      data-placement={placement.placement}
      data-reader-footnote
      data-reader-lookup
      data-reader-ignore-shortcuts
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => trapReaderPopoverFocus(event, popoverRef.current)}
      onPointerDown={(event) => event.stopPropagation()}
      role="dialog"
      style={placementStyle(placement)}
    >
      <header
        className={`${readerLookupHeaderClass} min-h-reader-footnote-header pr-reader-panel-block pl-reader-panel-inset text-meta-only font-semibold text-reader-strong`}
      >
        <span>Footnote</span>
        <IconButton
          className={readerLookupCloseClass}
          label="Close footnote"
          onClick={() => dismissal.requestDismissal()}
          ref={closeRef}
          size="compact"
        >
          <X aria-hidden="true" />
        </IconButton>
      </header>
      <div
        className={`${readerLookupScrollClass} ${content ? "reader-footnote-fragment" : ""} pb-reader-inset font-interface text-body-only leading-reader-footnote-copy`}
        data-reader-footnote-scroll
      >
        {content ? (
          renderNodes(content.nodes, onAction)
        ) : (
          <Alert className="wrap-normal">{message}</Alert>
        )}
      </div>
    </aside>
  );
}

function renderNodes(
  nodes: readonly EpubFootnoteNode[],
  onAction: ReaderFootnotePopoverProps["onAction"],
): ReactNode[] {
  return nodes.map((node, index) => renderNode(node, `${index}`, onAction));
}

function renderNode(
  node: EpubFootnoteNode,
  key: string,
  onAction: ReaderFootnotePopoverProps["onAction"],
): ReactNode {
  switch (node.type) {
    case "text":
      return node.text;
    case "image":
      return (
        <img
          alt={node.alt}
          className="mx-auto my-reader-compact-gap block max-h-reader-footnote-image max-w-full object-contain"
          key={key}
          src={node.src}
        />
      );
    case "link":
      return (
        <Button
          className="inline cursor-pointer rounded-none border-0 border-none border-current bg-transparent p-0 text-align-inherit text-reader-footnote-link underline underline-offset-reader-footnote keyboard-navigation:focus-visible:rounded-reader-search-mark keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-offset-2 keyboard-navigation:focus-visible:outline-reader-focus"
          data-reader-footnote-link
          key={key}
          onClick={() => onAction(node.action)}
          size={null}
          type="button"
          variant={null}
        >
          {renderNodes(node.children, onAction)}
        </Button>
      );
    case "element":
      return node.tag === "br"
        ? createElement("br", { key })
        : createElement(node.tag, { key }, renderNodes(node.children, onAction));
  }
}

function placementStyle(placement: ReaderFootnotePlacement) {
  return { left: placement.left, top: placement.top };
}
