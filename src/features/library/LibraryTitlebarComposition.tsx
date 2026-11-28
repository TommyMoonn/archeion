import { PanelLeft } from "lucide-react";
import {
  forwardRef,
  useCallback,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  type RefObject,
} from "react";

import { IconButton } from "../../components/IconButton";
import { WindowTitlebarAppActions } from "../../components/WindowTitlebar";
import { librarySidebarToggleLabel } from "./useLibrarySidebarState";

type LibraryTitlebarCompositionProps = {
  collapseAvailable: boolean;
  collapsed: boolean;
  expandedSidebarContentRef: RefObject<HTMLDivElement | null>;
  sidebarNavigationRef: RefObject<HTMLElement | null>;
  onCollapsedChange: (collapsed: boolean) => void;
  sidebarToggleAriaKeyShortcuts?: string;
};

export type LibraryTitlebarCompositionHandle = {
  toggleSidebar: () => void;
};

export const LibraryTitlebarComposition = forwardRef<
  LibraryTitlebarCompositionHandle,
  LibraryTitlebarCompositionProps
>(function LibraryTitlebarComposition(
  {
    collapseAvailable,
    collapsed,
    expandedSidebarContentRef,
    sidebarNavigationRef,
    onCollapsedChange,
    sidebarToggleAriaKeyShortcuts,
  },
  ref,
) {
  const collapseControlRef = useRef<HTMLButtonElement>(null);
  const removedFocusedControlRef = useRef(false);
  const isCollapsed = collapsed && collapseAvailable;
  const sidebarToggleLabel = librarySidebarToggleLabel(isCollapsed);

  const setCollapseControlRef = useCallback((control: HTMLButtonElement | null) => {
    const previousControl = collapseControlRef.current;
    if (!control && previousControl?.ownerDocument.activeElement === previousControl) {
      removedFocusedControlRef.current = true;
    }
    collapseControlRef.current = control;
  }, []);

  useLayoutEffect(() => {
    if (!collapseAvailable && removedFocusedControlRef.current) {
      const navigation = sidebarNavigationRef.current;
      const target =
        navigation?.querySelector<HTMLButtonElement>('button[aria-current="page"]') ??
        navigation?.querySelector<HTMLButtonElement>("button");
      target?.focus({ preventScroll: true });
    }
    removedFocusedControlRef.current = false;
  }, [collapseAvailable, sidebarNavigationRef]);

  const toggleSidebar = useCallback(() => {
    const nextCollapsed = !isCollapsed;
    if (
      nextCollapsed &&
      expandedSidebarContentRef.current?.contains(
        expandedSidebarContentRef.current.ownerDocument.activeElement,
      )
    ) {
      collapseControlRef.current?.focus({ preventScroll: true });
    }
    onCollapsedChange(nextCollapsed);
  }, [expandedSidebarContentRef, isCollapsed, onCollapsedChange]);
  useImperativeHandle(ref, () => ({ toggleSidebar }), [toggleSidebar]);

  return (
    <WindowTitlebarAppActions presentation={collapseAvailable ? "split" : undefined}>
      <div
        className={`library-titlebar-composition relative h-full overflow-hidden text-muted ${collapseAvailable ? "@container/library-titlebar w-sidebar-current" : "px-sidebar-inset"}`}
        data-collapse-available={collapseAvailable}
        data-sidebar-collapsed={isCollapsed}
      >
        <div
          className="library-titlebar-composition__drag-region absolute inset-0"
          data-tauri-drag-region
        />
        <span
          className={`library-titlebar-composition__wordmark flex w-max items-center text-ellipsis whitespace-nowrap font-app-display text-application-title text-text ${collapseAvailable ? "absolute inset-bs-titlebar-content inset-be-0 start-library-wordmark" : "relative h-full"}`}
          data-tauri-drag-region
          aria-hidden={isCollapsed || undefined}
        >
          Archeion
        </span>
        {collapseAvailable ? (
          <div
            aria-label="Library window actions"
            className="absolute inset-bs-titlebar-content inset-be-0 end-library-titlebar-actions flex items-center justify-end gap-standard-line"
            role="group"
          >
            <IconButton
              aria-keyshortcuts={sidebarToggleAriaKeyShortcuts}
              className="control-hover:bg-surface-shell-hover control-active:bg-surface-shell-active [&_.icon-slot]:collection-utility-icon"
              data-sidebar-direction={isCollapsed ? "expand-right" : "collapse-left"}
              key="sidebar-toggle"
              label={sidebarToggleLabel}
              onClick={toggleSidebar}
              ref={setCollapseControlRef}
              size="compact"
              tooltip={sidebarToggleLabel}
              tooltipPlacement="bottom"
            >
              <PanelLeft
                aria-hidden="true"
                className={`library-titlebar-composition__sidebar-icon translate-y-standard-line ${isCollapsed ? "-scale-x-100" : ""}`}
              />
            </IconButton>
          </div>
        ) : null}
      </div>
    </WindowTitlebarAppActions>
  );
});
