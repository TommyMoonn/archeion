import {
  ExternalLink,
  Check,
  Copy,
  Highlighter,
  Search,
  NotebookPen,
  Pencil,
  Trash2,
} from "lucide-react";
import type { KeyboardEvent as ReactKeyboardEvent, RefObject } from "react";

import { MenuItem } from "../../components/MenuItem";
import { Button } from "../../components/ui/button";
import { menuSurfaceClassName } from "../../components/ui/dropdown-menu";
import { cn } from "../../utils/cn";
import { useTransientSurfaceOwnership } from "../../utils/transientSurfaceOwnership";
import type { Annotation, BookmarkAnnotation, HighlightAnnotation } from "../../types/annotation";
import {
  READER_HIGHLIGHT_COLORS,
  normalizeReaderHighlightColor,
  type ReaderHighlightColor,
} from "./readerHighlights";
import { readerAnnotationRemoveLabel } from "./readerAnnotations";
import type { ReaderAnnotationMenuState } from "./useReaderAnnotationActionMenu";

const HIGHLIGHT_COLOR_LABELS: Record<ReaderHighlightColor, string> = {
  yellow: "Yellow",
  green: "Green",
  blue: "Blue",
  rose: "Rose",
};

const readerMenuItemClass =
  "text-reader-text control-hover:text-reader-strong control-hover:bg-reader-surface focus-visible:text-reader-strong focus-visible:bg-reader-surface control-active:text-reader-text control-active:control-hover:bg-reader-surface control-active:control-hover:text-reader-strong control-active:focus-visible:bg-reader-surface control-active:focus-visible:text-reader-strong";

type ReaderAnnotationActionMenuProps = {
  busyAnnotationId?: string;
  menu?: ReaderAnnotationMenuState;
  menuRef: RefObject<HTMLDivElement | null>;
  onBeginBookmarkRename: (annotation: BookmarkAnnotation) => void;
  onBeginRemoval: (annotation: Annotation) => void;
  onClose: (options?: { restoreFocus?: boolean }) => void;
  onCopyDetached: (annotation: Annotation) => void;
  onEditNote: (annotation: HighlightAnnotation) => void;
  onEscape: () => void;
  onNavigate: (annotation: Annotation) => void;
  onOpenColors: () => void;
  onRecolor: (annotation: HighlightAnnotation, color: ReaderHighlightColor) => Promise<boolean>;
  onRecover: (annotation: Annotation) => void;
};

export function ReaderAnnotationActionMenu({
  busyAnnotationId,
  menu,
  menuRef,
  onBeginBookmarkRename,
  onBeginRemoval,
  onClose,
  onCopyDetached,
  onEditNote,
  onEscape,
  onNavigate,
  onOpenColors,
  onRecolor,
  onRecover,
}: ReaderAnnotationActionMenuProps) {
  useTransientSurfaceOwnership({
    active: Boolean(menu),
    closeOnModalOpen: true,
    dismissOnOutsidePointer: true,
    elementRef: menuRef,
    kind: "popover",
    onDismiss: (reason) => {
      if (reason === "escape") {
        onEscape();
      } else if (reason === "outside-pointer") {
        onClose({ restoreFocus: true });
      } else {
        onClose();
      }
    },
    trigger: menu?.trigger,
  });

  if (!menu) return null;

  function runFromTrigger(action: (annotation: Annotation) => void) {
    onClose({ restoreFocus: true });
    action(menu!.annotation);
  }

  function beginInlineAction(action: (annotation: Annotation) => void) {
    onClose();
    action(menu!.annotation);
  }

  return (
    <div
      className={cn(
        menuSurfaceClassName,
        "absolute z-12 border-reader-line bg-reader-overlay p-menu-padding text-reader-text data-[placement=above]:-translate-y-full",
      )}
      data-reader-annotation-menu=""
      data-placement={menu.placement}
      onKeyDown={(event) => {
        moveMenuItemFocus(event);
      }}
      ref={menuRef}
      role="menu"
      style={{ right: menu.right, top: menu.top }}
    >
      {menu.mode === "colors" && menu.annotation.type === "highlight" ? (
        <div aria-label="Highlight color" role="group">
          {READER_HIGHLIGHT_COLORS.map((color) => {
            const selected = normalizeReaderHighlightColor(menu.annotation.color) === color;
            return (
              <Button
                aria-checked={selected}
                className={cn(
                  "menu-item grid w-full min-h-control-compact min-w-0 grid-cols-reader-annotation-color items-center gap-control-gap rounded-small border-0 border-none border-current bg-transparent px-input-gap py-menu-item-block text-start text-meta font-medium wrap-anywhere cursor-pointer focus-visible:-outline-offset-2 control-active:bg-action-neutral-active",
                  readerMenuItemClass,
                )}
                disabled={busyAnnotationId === menu.annotation.id}
                key={color}
                onClick={() => {
                  if (menu.annotation.type !== "highlight") return;
                  void onRecolor(menu.annotation, color).then((recolored) => {
                    if (recolored) onClose({ restoreFocus: true });
                  });
                }}
                role="menuitemradio"
                size={null}
                type="button"
                variant={null}
              >
                <span
                  aria-hidden="true"
                  className="size-reader-panel-edge flex-none rounded-full border-standard border-solid border-reader-annotation-swatch bg-reader-annotation-yellow data-[color=green]:bg-reader-annotation-green data-[color=blue]:bg-reader-annotation-blue data-[color=rose]:bg-reader-annotation-rose"
                  data-color={color}
                />
                <span className="min-w-0 wrap-anywhere whitespace-normal">
                  {HIGHLIGHT_COLOR_LABELS[color]}
                </span>
                {selected ? (
                  <span aria-hidden="true" className="icon-slot icon-slot--compact">
                    <Check />
                  </span>
                ) : null}
              </Button>
            );
          })}
        </div>
      ) : (
        <>
          <MenuItem
            className={readerMenuItemClass}
            disabled={
              menu.annotation.anchorStatus === "detached" || !menu.annotation.cfiRange?.trim()
            }
            icon={<ExternalLink />}
            onClick={() => runFromTrigger(onNavigate)}
          >
            Go to location
          </MenuItem>
          {menu.annotation.anchorStatus === "detached" ? (
            <>
              <MenuItem
                className={readerMenuItemClass}
                icon={<Search />}
                onClick={() => runFromTrigger(onRecover)}
              >
                Attempt to locate
              </MenuItem>
              <MenuItem
                className={readerMenuItemClass}
                icon={<Copy />}
                onClick={() => runFromTrigger(onCopyDetached)}
              >
                Copy annotation
              </MenuItem>
            </>
          ) : null}
          {menu.annotation.type === "highlight" ? (
            <>
              <MenuItem
                className={readerMenuItemClass}
                data-recolor-highlight
                icon={<Highlighter />}
                onClick={onOpenColors}
              >
                Recolor highlight
              </MenuItem>
              <MenuItem
                className={readerMenuItemClass}
                icon={<NotebookPen />}
                onClick={() =>
                  runFromTrigger((annotation) => {
                    if (annotation.type === "highlight") onEditNote(annotation);
                  })
                }
              >
                {menu.annotation.note?.trim() ? "Edit note" : "Add note"}
              </MenuItem>
            </>
          ) : null}
          {menu.annotation.type === "bookmark" ? (
            <MenuItem
              className={readerMenuItemClass}
              icon={<Pencil />}
              onClick={() =>
                beginInlineAction((annotation) => {
                  if (annotation.type === "bookmark") onBeginBookmarkRename(annotation);
                })
              }
            >
              Rename bookmark
            </MenuItem>
          ) : null}
          <MenuItem
            className={cn(
              readerMenuItemClass,
              "text-reader-danger control-hover:text-reader-danger focus-visible:text-reader-danger control-active:text-reader-danger control-active:control-hover:text-reader-danger control-active:focus-visible:text-reader-danger",
            )}
            danger
            icon={<Trash2 />}
            onClick={() => beginInlineAction(onBeginRemoval)}
          >
            {readerAnnotationRemoveLabel(menu.annotation)}
          </MenuItem>
        </>
      )}
    </div>
  );
}

function moveMenuItemFocus(event: ReactKeyboardEvent<HTMLElement>): boolean {
  if (!["ArrowDown", "ArrowLeft", "ArrowRight", "ArrowUp", "End", "Home"].includes(event.key)) {
    return false;
  }
  const menu = event.currentTarget.closest<HTMLElement>('[role="menu"]') ?? event.currentTarget;
  const items = Array.from(
    menu.querySelectorAll<HTMLButtonElement>('[role="menuitem"], [role="menuitemradio"]'),
  ).filter((item) => !item.disabled);
  if (items.length === 0) return false;
  const currentIndex = items.indexOf(document.activeElement as HTMLButtonElement);
  const nextIndex =
    event.key === "Home"
      ? 0
      : event.key === "End"
        ? items.length - 1
        : event.key === "ArrowDown" || event.key === "ArrowRight"
          ? (Math.max(currentIndex, -1) + 1) % items.length
          : (currentIndex <= 0 ? items.length : currentIndex) - 1;
  event.preventDefault();
  event.stopPropagation();
  items[nextIndex]?.focus();
  return true;
}
