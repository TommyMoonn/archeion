import { Maximize2, Download, ZoomOut, ZoomIn, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef } from "react";

import { Button } from "../../components/Button";
import { IconButton } from "../../components/IconButton";
import { LoadingStatus } from "../../components/LoadingStatus";
import { Alert } from "../../components/ui/alert";
import { useModalDialogLifecycle } from "../../components/useModalDialogLifecycle";
import type { ResolvedEpubIllustration } from "./epubIllustrationResolver";
import { useReaderSideSurfaceDismiss } from "./readerSideSurfaceDismissal";
import type { ReaderIllustrationExportState } from "./useReaderIllustrationExport";
import { useReaderIllustrationInteraction } from "./useReaderIllustrationInteraction";

type ReaderIllustrationViewerProps = Readonly<{
  error?: string;
  loading: boolean;
  onClose: (restoreFocus?: boolean) => void;
  onSaveImage?: () => void;
  resource?: ResolvedEpubIllustration;
  saveState?: ReaderIllustrationExportState;
}>;

const illustrationBarClass =
  "flex items-center justify-between gap-reader-panel-inset border-solid border-reader-line bg-reader-surface py-reader-compact-gap pr-reader-panel-edge pl-reader-inset";

export function ReaderIllustrationViewer({
  error,
  loading,
  onClose,
  onSaveImage,
  resource,
  saveState,
}: ReaderIllustrationViewerProps) {
  return (
    <ReaderIllustrationViewerInstance
      key={resource?.url ?? (loading ? "loading" : (error ?? "empty"))}
      error={error}
      loading={loading}
      onClose={onClose}
      onSaveImage={onSaveImage}
      resource={resource}
      saveState={saveState}
    />
  );
}

function ReaderIllustrationViewerInstance({
  error,
  loading,
  onClose,
  onSaveImage,
  resource,
  saveState = { status: "idle" },
}: ReaderIllustrationViewerProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const viewportRef = useRef<HTMLDivElement>(null);
  const suppressModalFocusRestorationRef = useRef<() => void>(() => undefined);
  const interaction = useReaderIllustrationInteraction(resource, dialogRef, viewportRef);
  const closeIllustration = useCallback(
    (restoreFocus = true) => {
      suppressModalFocusRestorationRef.current();
      onClose(restoreFocus);
    },
    [onClose],
  );
  const dismissal = useReaderSideSurfaceDismiss(
    (restoreFocus = true) => {
      closeIllustration(restoreFocus);
      return true;
    },
    true,
    "illustration",
  );
  const modal = useModalDialogLifecycle({
    dialogRef,
    onClose: dismissal.requestDismissal,
  });

  useLayoutEffect(() => {
    suppressModalFocusRestorationRef.current = modal.suppressFocusRestoration;
    return () => {
      suppressModalFocusRestorationRef.current = () => undefined;
    };
  }, [modal.suppressFocusRestoration]);

  useEffect(() => {
    const frame = window.requestAnimationFrame(() => closeRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, []);

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby="reader-illustration-title"
      className="w-reader-illustration-width max-w-none h-reader-illustration-height max-h-none overflow-hidden rounded-dialog border-standard border-solid border-reader-line bg-reader-bg p-0 text-reader-text shadow-app-dialog backdrop:bg-backdrop reader-illustration-narrow:w-reader-illustration-narrow-width reader-illustration-narrow:h-reader-illustration-narrow-height"
      data-reader-illustration=""
      data-reader-ignore-shortcuts
      onCancel={(event) => {
        event.preventDefault();
        dismissal.requestDismissal();
      }}
      onClick={modal.onClick}
      onPointerDown={modal.onPointerDown}
      onKeyDown={interaction.handleKeyDown}
    >
      <div className="grid h-full min-h-0 grid-rows-reader-illustration">
        <header className={`${illustrationBarClass} border-0 border-b`}>
          <div>
            <h2
              className="m-0 font-app-display text-section-title-size font-regular text-reader-strong"
              id="reader-illustration-title"
            >
              Illustration
            </h2>
            {resource ? (
              <p className="m-0 mt-control-inset text-caption-size text-reader-muted tabular-nums">
                {resource.width} × {resource.height} · {mediaTypeLabel(resource.mediaType)}
              </p>
            ) : null}
          </div>
          <IconButton
            className="shrink-0 text-reader-muted control-hover:text-reader-muted control-active:text-reader-muted"
            label="Close illustration"
            onClick={() => dismissal.requestDismissal()}
            ref={closeRef}
          >
            <X aria-hidden="true" />
          </IconButton>
        </header>

        <div
          ref={viewportRef}
          aria-busy={loading || undefined}
          aria-label={interaction.viewportLabel}
          className="reader-illustration-checker block min-h-0 min-w-0 overflow-auto overscroll-contain text-reader-muted scrollbar-gutter-stable data-pannable:touch-none data-pannable:cursor-grab data-panning:cursor-grabbing"
          data-reader-illustration-viewport=""
          data-pannable={interaction.pannable || undefined}
          onLostPointerCapture={interaction.handleLostPointerCapture}
          onPointerCancel={interaction.handlePointerCancel}
          onPointerDown={interaction.handlePointerDown}
          onPointerMove={interaction.handlePointerMove}
          onPointerUp={interaction.handlePointerUp}
          tabIndex={0}
        >
          <div className="relative min-h-full min-w-full" style={interaction.canvasStyle}>
            {loading ? <LoadingStatus message="Opening illustration" /> : null}
            {error ? (
              <Alert
                className="absolute top-1/2 left-1/2 max-w-reader-illustration-message -translate-x-1/2 -translate-y-1/2 rounded-control border-standard border-solid border-reader-line bg-reader-surface px-reader-panel-inset py-reader-panel-edge text-center wrap-normal text-reader-danger"
                data-reader-illustration-error=""
                data-tone="error"
              >
                {error}
              </Alert>
            ) : null}
            {resource ? (
              <img
                alt={resource.accessibility?.alternativeText}
                className="absolute m-0 block max-h-none max-w-none object-contain select-none"
                draggable={false}
                src={resource.url}
                style={interaction.imageStyle}
              />
            ) : null}
          </div>
        </div>

        <footer
          className={`${illustrationBarClass} flex-wrap border-0 border-t reader-illustration-narrow:flex-col reader-illustration-narrow:items-stretch [&_[data-slot=button]]:border-reader-line [&_[data-slot=button]]:control-hover:border-reader-line [&_[data-slot=button]]:control-active:border-reader-line`}
        >
          <div className="flex items-center gap-control-gap">
            <IconButton
              disabled={!interaction.canZoomOut}
              label="Zoom out"
              onClick={interaction.zoomOut}
            >
              <ZoomOut aria-hidden="true" />
            </IconButton>
            <output
              aria-live="polite"
              className="min-w-reader-illustration-zoom-label text-center text-meta-only text-reader-strong tabular-nums"
            >
              {interaction.zoomLabel}
            </output>
            <IconButton
              disabled={!interaction.canZoomIn}
              label="Zoom in"
              onClick={interaction.zoomIn}
            >
              <ZoomIn aria-hidden="true" />
            </IconButton>
          </div>
          <div className="flex items-center gap-control-gap reader-illustration-narrow:grid reader-illustration-narrow:grid-cols-2 reader-illustration-narrow:items-stretch">
            {resource && onSaveImage ? (
              <Button
                disabled={saveState.status === "saving"}
                icon={<Download aria-hidden="true" />}
                onClick={onSaveImage}
                variant="primary"
              >
                {saveState.status === "saving" ? "Saving…" : "Save image"}
              </Button>
            ) : null}
            <Button disabled={!resource} onClick={interaction.fitToViewport} variant="secondary">
              Fit to viewport
            </Button>
            <Button
              disabled={!resource}
              icon={<Maximize2 aria-hidden="true" />}
              onClick={interaction.showActualSize}
              variant="secondary"
            >
              Actual size
            </Button>
            <Button disabled={!resource} onClick={interaction.fitToViewport} variant="ghost">
              Reset
            </Button>
          </div>
          {saveState.message ? (
            <p
              className="m-0 basis-full text-end text-caption-size text-reader-muted data-[tone=error]:text-reader-danger"
              data-tone={saveState.status === "error" ? "error" : undefined}
              role={saveState.status === "error" ? "alert" : "status"}
            >
              {saveState.message}
            </p>
          ) : null}
        </footer>
      </div>
    </dialog>
  );
}

function mediaTypeLabel(mediaType: string): string {
  return mediaType.slice("image/".length).toUpperCase();
}
