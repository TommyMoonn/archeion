import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Minus, X } from "lucide-react";
import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Tooltip } from "./Tooltip";

type WindowTitlebarProps = {
  canMaximize: boolean;
  utility?: boolean;
};

let appActionsHost: Element | null = null;
const appActionsHostListeners = new Set<() => void>();

function setAppActionsHost(host: Element | null): void {
  if (appActionsHost === host) return;
  appActionsHost = host;
  appActionsHostListeners.forEach((listener) => listener());
}

function subscribeToAppActionsHost(listener: () => void): () => void {
  appActionsHostListeners.add(listener);
  return () => appActionsHostListeners.delete(listener);
}

export function WindowTitlebarAppActions({
  children,
  presentation,
}: {
  children: ReactNode;
  presentation?: "split";
}) {
  const host = useSyncExternalStore(
    subscribeToAppActionsHost,
    () => appActionsHost,
    () => null,
  );

  return host
    ? createPortal(
        <div
          className={
            presentation === "split"
              ? "window-titlebar__navigation-plane relative h-full bg-surface-sidebar after:pointer-events-none after:absolute after:inset-bs-0 after:inset-be-0 after:end-0 after:w-standard-line after:bg-line-subtle"
              : "h-full"
          }
          data-window-titlebar-presentation={presentation}
        >
          {children}
        </div>,
        host,
      )
    : null;
}

export function WindowTitlebarAppActionsHost() {
  return (
    <div
      className="window-titlebar__app-actions flex h-window-titlebar flex-none items-stretch empty:hidden"
      data-window-titlebar-app-actions
      ref={setAppActionsHost}
    />
  );
}

function MaximizeWindowIcon() {
  return (
    <svg
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth="1.7"
      viewBox="0 0 24 24"
    >
      <rect height="14" rx="1.5" width="14" x="5" y="5" />
    </svg>
  );
}

function RestoreWindowIcon() {
  return (
    <svg
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth="1.7"
      viewBox="0 0 24 24"
    >
      <path d="M9 5.5h8.5A1.5 1.5 0 0 1 19 7v8" />
      <rect height="10" rx="1" width="10" x="5" y="9" />
    </svg>
  );
}

const windowControlClass =
  "grid h-window-titlebar w-window-control cursor-pointer place-items-center rounded-none border-0 bg-transparent p-0 text-muted";
const windowControlHover = "control-hover:bg-surface-shell-hover control-hover:text-text-strong";
const windowControlIconClass =
  "grid size-icon-slot-standard place-items-center [&>svg]:block [&>svg]:size-icon-glyph-standard";

function WindowTitlebarControls({
  appWindow,
  canMaximize,
}: {
  appWindow: ReturnType<typeof getCurrentWindow>;
  canMaximize: boolean;
}) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!canMaximize) return;

    let active = true;
    let unlisten: (() => void) | null = null;
    let latestRequest = 0;

    const syncMaximizedState = async () => {
      const request = ++latestRequest;
      try {
        const [nextMaximized, nextFullscreen] = await Promise.all([
          appWindow.isMaximized(),
          appWindow.isFullscreen(),
        ]);
        if (active && request === latestRequest) {
          setMaximized(nextMaximized || nextFullscreen);
        }
      } catch {
        if (active && request === latestRequest) {
          setMaximized(false);
        }
      }
    };

    const subscribe = async () => {
      try {
        const stopListening = await appWindow.onResized(() => {
          void syncMaximizedState();
        });
        if (!active) {
          stopListening();
          return;
        }
        unlisten = stopListening;
      } catch {
        // The initial state query still works if resize events are unavailable.
      }

      await syncMaximizedState();
    };

    void subscribe();

    return () => {
      active = false;
      unlisten?.();
    };
  }, [appWindow, canMaximize]);

  return (
    <div
      className="window-titlebar__controls flex h-window-titlebar self-stretch"
      role="group"
      aria-label="Window controls"
    >
      <Tooltip content="Minimize window" placement="bottom">
        <button
          aria-label="Minimize window"
          className={`${windowControlClass} ${windowControlHover}`}
          onClick={() => void appWindow.minimize()}
          type="button"
        >
          <span
            aria-hidden="true"
            className={windowControlIconClass}
            data-window-control-icon="minimize"
          >
            <Minus strokeWidth={1.7} />
          </span>
        </button>
      </Tooltip>
      {canMaximize ? (
        <Tooltip content={maximized ? "Restore window" : "Maximize window"} placement="bottom">
          <button
            aria-label="Maximize or restore window"
            className={`${windowControlClass} ${windowControlHover}`}
            data-window-control-state={maximized ? "maximized" : "normal"}
            onClick={() => void appWindow.toggleMaximize()}
            type="button"
          >
            <span
              aria-hidden="true"
              className={windowControlIconClass}
              data-window-control-icon={maximized ? "restore" : "maximize"}
            >
              {maximized ? <RestoreWindowIcon /> : <MaximizeWindowIcon />}
            </span>
          </button>
        </Tooltip>
      ) : null}
      <Tooltip content="Close window" placement="bottom">
        <button
          aria-label="Close window"
          className={`${windowControlClass} control-hover:bg-window-close control-hover:text-window-close-text`}
          onClick={() => void appWindow.close()}
          type="button"
        >
          <span
            aria-hidden="true"
            className={windowControlIconClass}
            data-window-control-icon="close"
          >
            <X strokeWidth={1.7} />
          </span>
        </button>
      </Tooltip>
    </div>
  );
}

export function WindowTitlebar({ canMaximize, utility = false }: WindowTitlebarProps) {
  if (!isTauri()) {
    return null;
  }

  const appWindow = getCurrentWindow();

  return (
    <header
      aria-label="Window titlebar"
      className={`window-titlebar relative z-20 flex h-window-titlebar flex-none select-none items-center justify-between border-0 border-b border-solid text-muted has-data-[window-titlebar-presentation=split]:border-b-0 has-data-[window-titlebar-presentation=split]:bg-surface-main ${utility ? "bg-canvas-deep border-line-subtle" : "bg-surface-app-frame border-line"}`}
    >
      <WindowTitlebarAppActionsHost />
      <div
        className="window-titlebar__drag-region flex min-w-0 flex-1 items-center self-stretch"
        data-tauri-drag-region
      />
      <WindowTitlebarControls appWindow={appWindow} canMaximize={canMaximize} />
    </header>
  );
}
