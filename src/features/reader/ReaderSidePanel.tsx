import { X } from "lucide-react";
import { forwardRef, useContext, useImperativeHandle, type ReactNode, type Ref } from "react";
import { createPortal } from "react-dom";

import { IconButton } from "../../components/IconButton";
import { ReaderPanelFrameContext } from "./readerPanelFrameContext";

type ReaderSidePanelProps = {
  accessibleLabel: string;
  ariaBusy?: boolean;
  children: ReactNode;
  className?: string;
  closeLabel?: string;
  closeButtonRef?: Ref<HTMLButtonElement>;
  eyebrow: string;
  headerActions?: ReactNode;
  headerLeading?: ReactNode;
  hidden?: boolean;
  id?: string;
  ignoreReaderShortcuts?: boolean;
  onClose?: () => void;
  tabIndex?: number;
  title: string;
  titleId?: string;
  wide?: boolean;
};

export const ReaderSidePanel = forwardRef<HTMLElement, ReaderSidePanelProps>(
  function ReaderSidePanel(
    {
      accessibleLabel,
      ariaBusy,
      children,
      className = "",
      closeLabel,
      closeButtonRef,
      eyebrow,
      headerActions,
      headerLeading,
      hidden,
      id,
      ignoreReaderShortcuts = false,
      onClose,
      tabIndex,
      title,
      titleId,
      wide = false,
    },
    ref,
  ) {
    const host = useContext(ReaderPanelFrameContext);
    if (host) {
      return (
        <HostedReaderPanel host={host} panelRef={ref} headerActions={headerActions}>
          {children}
        </HostedReaderPanel>
      );
    }
    return (
      <aside
        aria-busy={ariaBusy || undefined}
        aria-label={accessibleLabel}
        className={[
          "absolute top-0 end-0 bottom-0 z-7 flex min-w-0 flex-col overflow-hidden overscroll-contain border-0 border-s border-solid border-reader-line bg-reader-panel text-reader-text shadow-app-drawer backdrop-blur-reader-panel reader-side-narrow:w-reader-side-narrow",
          "reader-panel-icon:text-reader-muted reader-panel-icon:control-hover:bg-reader-surface reader-panel-icon:control-hover:text-reader-strong",
          wide ? "w-reader-side-wide" : "w-reader-side-standard",
          className,
        ]
          .filter(Boolean)
          .join(" ")}
        data-reader-panel=""
        data-reader-ignore-shortcuts={ignoreReaderShortcuts || undefined}
        hidden={hidden}
        id={id}
        onClick={(event) => event.stopPropagation()}
        onPointerDown={(event) => event.stopPropagation()}
        ref={ref}
        tabIndex={tabIndex}
      >
        <header
          className="flex min-h-reader-panel-header flex-none items-center justify-between border-0 border-b border-solid border-reader-line p-reader-panel-inset"
          data-reader-panel-header=""
        >
          {headerLeading ? (
            <div className="me-reader-panel-leading flex flex-none items-center">
              {headerLeading}
            </div>
          ) : null}
          <div className="min-w-0 flex-1">
            <p className="m-0 text-caption-size font-semibold tracking-reader-panel-eyebrow text-reader-muted uppercase">
              {eyebrow}
            </p>
            <h2
              className="m-0 mt-reader-panel-title font-app-display text-heading text-reader-strong"
              id={titleId}
            >
              {title}
            </h2>
          </div>
          {headerActions || onClose ? (
            <div className="flex flex-none items-center gap-reader-panel-gap">
              {headerActions}
              {onClose && closeLabel ? (
                <IconButton
                  label={closeLabel}
                  onClick={onClose}
                  ref={closeButtonRef}
                  size="compact"
                >
                  <X aria-hidden="true" />
                </IconButton>
              ) : null}
            </div>
          ) : null}
        </header>
        {children}
      </aside>
    );
  },
);

function HostedReaderPanel({
  host,
  panelRef,
  headerActions,
  children,
}: {
  host: NonNullable<React.ContextType<typeof ReaderPanelFrameContext>>;
  panelRef: Ref<HTMLElement>;
  headerActions?: ReactNode;
  children: ReactNode;
}) {
  useImperativeHandle(panelRef, () => host.panelRef.current!, [host]);
  return (
    <>
      {host.actionsHost && headerActions ? createPortal(headerActions, host.actionsHost) : null}
      {children}
    </>
  );
}
