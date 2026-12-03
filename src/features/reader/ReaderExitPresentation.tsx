import { useLayoutEffect, useRef } from "react";

import { Button } from "../../components/Button";
import { readerStageClass, readerSurfaceButtonClass } from "./readerPresentationStyles";
import type { ReaderExitFailure } from "./useReaderControlledTransitions";

export function ReaderExitPresentation({
  standalone = false,
  failure,
  toolbarExpanded,
  onReturn,
}: {
  standalone?: boolean;
  failure: ReaderExitFailure | null;
  toolbarExpanded: boolean;
  onReturn: () => void;
}) {
  const recoveryRef = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (failure) recoveryRef.current?.focus({ preventScroll: true });
  }, [failure]);

  return (
    <div
      className="absolute inset-0 flex flex-col bg-reader-bg text-reader-text"
      data-reader-exit
      data-exit-pending={!failure || undefined}
      data-exit-failure={failure ?? undefined}
    >
      <div
        className="flex-none min-h-reader-toolbar"
        aria-hidden="true"
        data-reader-exit-clearance
        hidden={!toolbarExpanded}
      />
      <section
        className={`${readerStageClass} flex-col items-center justify-center gap-reader-inset p-dialog-panel text-center`}
        data-reader-stage
      >
        <p
          className="m-0 max-w-reader-exit-copy text-reader-muted"
          role={failure ? "alert" : "status"}
        >
          {standalone
            ? failure
              ? "The Reader could not be closed. Try again."
              : "Closing Reader…"
            : failure === "timeout"
              ? "Returning to the Library took too long. Try again."
              : failure === "rejected"
                ? "The destination could not be opened. Return to the Library to continue."
                : "Returning to Library…"}
        </p>
        {failure ? (
          <Button
            className={`${readerSurfaceButtonClass} control-hover:border-reader-line control-hover:bg-reader-bg control-active:control-hover:bg-reader-bg`}
            ref={recoveryRef}
            onClick={onReturn}
            variant="secondary"
          >
            {standalone ? "Close Reader" : "Return to Library"}
          </Button>
        ) : null}
      </section>
    </div>
  );
}
