import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
} from "react";

type ReaderProgressPreview = Readonly<{
  chapterLabel?: string;
  percentage: number;
}>;

type ReaderProgressBarProps = {
  onSeek?: (percentage: number) => Promise<boolean>;
  percentage: number;
  placement: "top" | "side";
  resolveSeekPreview?: (percentage: number) => ReaderProgressPreview | null;
  seekable?: boolean;
};

const READER_PROGRESS_KEYBOARD_STEP = 1;
const READER_PROGRESS_PREVIEW_EDGE_INSET = 8;

function clampPercentage(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(100, Math.max(0, value));
}

function previewLabel(preview: ReaderProgressPreview): string {
  const percentage = `${Math.round(preview.percentage)}%`;
  return preview.chapterLabel ? `${percentage} · ${preview.chapterLabel}` : percentage;
}

function supportsHoverPreview(pointerType: string): boolean {
  return pointerType === "mouse" || pointerType === "pen";
}

export function ReaderProgressBar({
  onSeek,
  percentage,
  placement,
  resolveSeekPreview,
  seekable = false,
}: ReaderProgressBarProps) {
  const progressElementRef = useRef<HTMLDivElement>(null);
  const previewElementRef = useRef<HTMLSpanElement>(null);
  const activePointerRef = useRef<number | null>(null);
  const hoverPointerRef = useRef(false);
  const focusPreviewRef = useRef<ReaderProgressPreview | null>(null);
  const focusOwnsPreviewRef = useRef(false);
  const previewRef = useRef<ReaderProgressPreview | null>(null);
  const previewFrameRef = useRef<number | null>(null);
  const pendingPointerRef = useRef<{
    target: HTMLDivElement;
    clientX: number;
    clientY: number;
  } | null>(null);
  const [preview, setPreviewState] = useState<ReaderProgressPreview | null>(null);
  const currentPercentage = clampPercentage(percentage);
  const visiblePreview = seekable ? preview : null;
  const currentPreview = useMemo(
    () =>
      seekable
        ? (resolveSeekPreview?.(currentPercentage) ?? { percentage: currentPercentage })
        : null,
    [currentPercentage, resolveSeekPreview, seekable],
  );

  const setPreview = useCallback(
    (nextPercentage: number | null) => {
      if (nextPercentage === null || !seekable) {
        previewRef.current = null;
        setPreviewState(null);
        return null;
      }

      const normalized = clampPercentage(nextPercentage);
      const nextPreview = resolveSeekPreview?.(normalized) ?? { percentage: normalized };
      const previous = previewRef.current;
      if (
        previous?.percentage === nextPreview.percentage &&
        previous.chapterLabel === nextPreview.chapterLabel
      )
        return previous;
      previewRef.current = nextPreview;
      setPreviewState(nextPreview);
      return nextPreview;
    },
    [resolveSeekPreview, seekable],
  );

  const restoreFocusPreview = useCallback(() => {
    if (focusOwnsPreviewRef.current && focusPreviewRef.current) {
      previewRef.current = focusPreviewRef.current;
      setPreviewState(focusPreviewRef.current);
      return;
    }

    setPreview(null);
  }, [setPreview]);

  const percentageFromPointer = useCallback(
    (target: HTMLDivElement, clientX: number, clientY: number) => {
      const rect = target.getBoundingClientRect();
      const size = placement === "side" ? rect.height : rect.width;
      if (size <= 0) return currentPercentage;
      const offset = placement === "side" ? clientY - rect.top : clientX - rect.left;
      return clampPercentage((offset / size) * 100);
    },
    [currentPercentage, placement],
  );

  const measurePreviewAnchor = useCallback(() => {
    const progressElement = progressElementRef.current;
    const previewElement = previewElementRef.current;
    if (!visiblePreview || !progressElement || !previewElement) return;

    const isVertical = placement === "side";
    const trackSize = isVertical ? progressElement.clientHeight : progressElement.clientWidth;
    const previewSize = isVertical ? previewElement.offsetHeight : previewElement.offsetWidth;
    if (trackSize <= 0 || previewSize <= 0) {
      previewElement.style.removeProperty("--reader-progress-preview-anchor");
      return;
    }

    const midpoint = trackSize / 2;
    const minimum = Math.min(previewSize / 2 + READER_PROGRESS_PREVIEW_EDGE_INSET, midpoint);
    const maximum = Math.max(
      trackSize - previewSize / 2 - READER_PROGRESS_PREVIEW_EDGE_INSET,
      midpoint,
    );
    const requested = (trackSize * visiblePreview.percentage) / 100;
    const nextAnchor = Math.round(Math.min(Math.max(requested, minimum), maximum) * 100) / 100;

    previewElement.style.setProperty("--reader-progress-preview-anchor", `${nextAnchor}px`);
  }, [placement, visiblePreview]);

  useLayoutEffect(() => {
    const previewElement = previewElementRef.current;
    if (!visiblePreview || !previewElement) return;

    measurePreviewAnchor();
    window.addEventListener("resize", measurePreviewAnchor);
    return () => {
      window.removeEventListener("resize", measurePreviewAnchor);
      previewElement.style.removeProperty("--reader-progress-preview-anchor");
    };
  }, [measurePreviewAnchor, visiblePreview]);

  const cancelPointerPreview = useCallback(() => {
    if (previewFrameRef.current !== null) window.cancelAnimationFrame(previewFrameRef.current);
    previewFrameRef.current = null;
    pendingPointerRef.current = null;
  }, []);

  useEffect(() => cancelPointerPreview, [cancelPointerPreview, percentageFromPointer, setPreview]);

  const schedulePointerPreview = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      pendingPointerRef.current = {
        target: event.currentTarget,
        clientX: event.clientX,
        clientY: event.clientY,
      };
      if (previewFrameRef.current !== null) return;
      previewFrameRef.current = window.requestAnimationFrame(() => {
        previewFrameRef.current = null;
        const pending = pendingPointerRef.current;
        pendingPointerRef.current = null;
        if (pending)
          setPreview(percentageFromPointer(pending.target, pending.clientX, pending.clientY));
      });
    },
    [percentageFromPointer, setPreview],
  );

  const commitSeek = useCallback(
    (targetPercentage: number) => {
      if (!seekable || !onSeek) return;
      const committedPercentage = clampPercentage(targetPercentage);
      const restoreCurrentPreview = () => {
        if (!focusOwnsPreviewRef.current) return;
        const restoredPreview = setPreview(currentPercentage);
        focusPreviewRef.current = restoredPreview;
      };
      void onSeek(committedPercentage).then((succeeded) => {
        if (!succeeded) restoreCurrentPreview();
      }, restoreCurrentPreview);
    },
    [currentPercentage, onSeek, seekable, setPreview],
  );

  const handleFocus = useCallback(() => {
    if (activePointerRef.current !== null) return;
    focusOwnsPreviewRef.current = true;
    focusPreviewRef.current = setPreview(currentPercentage);
  }, [currentPercentage, setPreview]);

  const handleBlur = useCallback(() => {
    focusOwnsPreviewRef.current = false;
    focusPreviewRef.current = null;
    if (activePointerRef.current === null && !hoverPointerRef.current) setPreview(null);
  }, [setPreview]);

  const handlePointerEnter = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (!supportsHoverPreview(event.pointerType)) return;
      hoverPointerRef.current = true;
      if (activePointerRef.current === null)
        setPreview(percentageFromPointer(event.currentTarget, event.clientX, event.clientY));
    },
    [percentageFromPointer, setPreview],
  );

  const handlePointerLeave = useCallback(() => {
    hoverPointerRef.current = false;
    if (activePointerRef.current !== null) return;
    cancelPointerPreview();
    restoreFocusPreview();
  }, [cancelPointerPreview, restoreFocusPreview]);

  const handlePointerDown = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (!seekable || !onSeek || event.button !== 0) return;
      event.preventDefault();
      cancelPointerPreview();
      activePointerRef.current = event.pointerId;
      if (supportsHoverPreview(event.pointerType)) hoverPointerRef.current = true;
      if (document.activeElement !== event.currentTarget) {
        event.currentTarget.focus({ preventScroll: true });
      }
      event.currentTarget.setPointerCapture?.(event.pointerId);
      setPreview(percentageFromPointer(event.currentTarget, event.clientX, event.clientY));
    },
    [cancelPointerPreview, onSeek, percentageFromPointer, seekable, setPreview],
  );

  const handlePointerMove = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (activePointerRef.current === event.pointerId) {
        event.preventDefault();
        schedulePointerPreview(event);
        return;
      }
      if (activePointerRef.current !== null || !supportsHoverPreview(event.pointerType)) return;
      hoverPointerRef.current = true;
      schedulePointerPreview(event);
    },
    [schedulePointerPreview],
  );

  const handlePointerUp = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (activePointerRef.current !== event.pointerId) return;
      event.preventDefault();
      cancelPointerPreview();
      const targetPercentage = percentageFromPointer(
        event.currentTarget,
        event.clientX,
        event.clientY,
      );
      activePointerRef.current = null;
      if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
        event.currentTarget.releasePointerCapture?.(event.pointerId);
      }
      if (hoverPointerRef.current || focusOwnsPreviewRef.current) {
        const finalPreview = setPreview(targetPercentage);
        if (focusOwnsPreviewRef.current) focusPreviewRef.current = finalPreview;
      } else {
        restoreFocusPreview();
      }
      commitSeek(targetPercentage);
    },
    [cancelPointerPreview, commitSeek, percentageFromPointer, restoreFocusPreview, setPreview],
  );

  const handlePointerCancel = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (activePointerRef.current !== event.pointerId) return;
      cancelPointerPreview();
      activePointerRef.current = null;
      hoverPointerRef.current = false;
      if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
        event.currentTarget.releasePointerCapture?.(event.pointerId);
      }
      restoreFocusPreview();
    },
    [cancelPointerPreview, restoreFocusPreview],
  );

  const handleKeyDown = useCallback(
    (event: KeyboardEvent<HTMLDivElement>) => {
      if (!seekable || !onSeek) return;

      const basePercentage = previewRef.current?.percentage ?? currentPercentage;
      let targetPercentage: number;
      switch (event.key) {
        case "ArrowLeft":
          targetPercentage = basePercentage - READER_PROGRESS_KEYBOARD_STEP;
          break;
        case "ArrowRight":
          targetPercentage = basePercentage + READER_PROGRESS_KEYBOARD_STEP;
          break;
        case "ArrowUp":
          targetPercentage =
            basePercentage +
            (placement === "side" ? -READER_PROGRESS_KEYBOARD_STEP : READER_PROGRESS_KEYBOARD_STEP);
          break;
        case "ArrowDown":
          targetPercentage =
            basePercentage +
            (placement === "side" ? READER_PROGRESS_KEYBOARD_STEP : -READER_PROGRESS_KEYBOARD_STEP);
          break;
        case "Home":
          targetPercentage = 0;
          break;
        case "End":
          targetPercentage = 100;
          break;
        default:
          return;
      }

      event.preventDefault();
      event.stopPropagation();
      cancelPointerPreview();
      focusOwnsPreviewRef.current = true;
      const nextPreview = setPreview(targetPercentage);
      focusPreviewRef.current = nextPreview;
      if (nextPreview) commitSeek(nextPreview.percentage);
    },
    [cancelPointerPreview, commitSeek, currentPercentage, onSeek, placement, seekable, setPreview],
  );

  const vertical = placement === "side";
  const placementClass = vertical
    ? "top-reader-progress-side start-reader-toolbar-tight-edge bottom-reader-compact-gap w-reader-progress-side-track"
    : "top-reader-header inset-x-0 h-reader-progress-top-track w-full";
  const seekableClass = seekable
    ? `cursor-pointer touch-none overflow-visible before:absolute ${vertical ? "before:inset-y-0 before:-inset-x-2" : "before:inset-x-0 before:-inset-y-2"} keyboard-navigation:focus-visible:before:rounded-pill keyboard-navigation:focus-visible:before:outline-2 keyboard-navigation:focus-visible:before:outline-offset-2 keyboard-navigation:focus-visible:before:outline-reader-focus`
    : "";
  const valueText = currentPreview
    ? previewLabel(currentPreview)
    : `${Math.round(currentPercentage)}%`;
  const previewPositionStyle = visiblePreview
    ? ({
        "--reader-progress-preview-position": `${visiblePreview.percentage}%`,
      } as CSSProperties)
    : undefined;
  return (
    <div
      aria-label="Reading progress"
      aria-orientation={seekable ? (placement === "side" ? "vertical" : "horizontal") : undefined}
      aria-valuemax={100}
      aria-valuemin={0}
      aria-valuenow={Math.round(currentPercentage)}
      aria-valuetext={seekable ? valueText : undefined}
      className={`absolute z-4 outline-none outline-0 ${placementClass} ${seekableClass}`}
      data-reader-progress
      data-placement={placement}
      ref={progressElementRef}
      data-reader-ignore-shortcuts={seekable ? "" : undefined}
      data-seekable={seekable ? "" : undefined}
      onBlur={seekable ? handleBlur : undefined}
      onFocus={seekable ? handleFocus : undefined}
      onKeyDown={seekable ? handleKeyDown : undefined}
      onLostPointerCapture={seekable ? handlePointerCancel : undefined}
      onPointerCancel={seekable ? handlePointerCancel : undefined}
      onPointerDown={seekable ? handlePointerDown : undefined}
      onPointerEnter={seekable ? handlePointerEnter : undefined}
      onPointerLeave={seekable ? handlePointerLeave : undefined}
      onPointerMove={seekable ? handlePointerMove : undefined}
      onPointerUp={seekable ? handlePointerUp : undefined}
      role={seekable ? "slider" : "progressbar"}
      tabIndex={seekable ? 0 : undefined}
    >
      <span
        aria-hidden="true"
        className="absolute inset-0 block overflow-hidden rounded-pill bg-reader-surface"
        data-reader-progress-track
      >
        <span
          className="block size-full bg-accent transition-reader-progress"
          data-reader-progress-fill
          style={
            placement === "side"
              ? { height: `${currentPercentage}%` }
              : { width: `${currentPercentage}%` }
          }
        />
      </span>
      {visiblePreview ? (
        <>
          <span
            aria-hidden="true"
            className={`pointer-events-none absolute z-3 size-reader-progress-handle -translate-x-1/2 -translate-y-1/2 rounded-circle border-2 border-solid border-reader-bg bg-accent ${vertical ? "top-reader-seek-position left-1/2" : "top-1/2 left-reader-seek-position"}`}
            data-reader-progress-handle
            style={previewPositionStyle}
          />
          <span
            aria-hidden="true"
            className={`pointer-events-none absolute z-2 grid w-max max-w-reader-progress-viewport gap-reader-progress-top-track rounded-control border-standard border-solid border-reader-progress-border bg-reader-progress-preview px-2 py-reader-progress-preview-block text-caption-size leading-control-label text-reader-text shadow-app-card ${vertical ? "top-reader-progress-preview start-reader-progress-preview-offset -translate-y-1/2" : "top-reader-progress-preview-offset left-reader-progress-preview -translate-x-1/2"}`}
            data-reader-progress-preview
            ref={previewElementRef}
            style={previewPositionStyle}
          >
            <strong className="max-w-reader-progress-label truncate text-reader-strong tabular-nums">
              {Math.round(visiblePreview.percentage)}%
            </strong>
            {visiblePreview.chapterLabel ? (
              <span className="max-w-reader-progress-label truncate text-reader-muted">
                {visiblePreview.chapterLabel}
              </span>
            ) : null}
          </span>
        </>
      ) : null}
    </div>
  );
}
