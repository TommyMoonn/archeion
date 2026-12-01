import { BookOpenText, NotebookPen } from "lucide-react";
import {
  forwardRef,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";

import { Tooltip } from "../../components/Tooltip";
import { IconButton } from "../../components/IconButton";
import { Button } from "../../components/ui/button";
import { menuSurfaceClassName } from "../../components/ui/dropdown-menu";
import { cn } from "../../utils/cn";
import { useTransientSurfaceOwnership } from "../../utils/transientSurfaceOwnership";
import { READER_HIGHLIGHT_COLORS, type ReaderHighlightColor } from "./readerHighlights";
import {
  normalizeClientRect,
  placeHighlightPalette,
  type ClientRect,
} from "./readerHighlightPaletteAnchor";
import { useReaderSideSurfaceDismiss } from "./readerSideSurfaceDismissal";

export type HighlightPaletteChoice = ReaderHighlightColor | "none";

type ReaderHighlightPaletteProps = {
  allowAnnotations?: boolean;
  anchorRect: ClientRect;
  busy: boolean;
  defineAvailable?: boolean;
  defineBusy?: boolean;
  defineLabel?: "Define" | "Manage dictionaries";
  defineUnavailableReason?: string;
  hasAttachedNote?: boolean;
  noteActionLabel: "Add note" | "Edit note" | "Highlight and add note";
  onChoose: (choice: HighlightPaletteChoice) => void;
  onDismiss: (restoreFocus?: boolean) => void;
  onDefine?: () => void;
  onNote: () => void;
  selectedColor?: ReaderHighlightColor;
  viewportRect: ClientRect;
};

const PALETTE_OPTIONS: readonly HighlightPaletteChoice[] = [...READER_HIGHLIGHT_COLORS, "none"];
const paletteChoiceClass: Record<HighlightPaletteChoice, string> = {
  yellow: "bg-reader-highlight-yellow",
  green: "bg-reader-highlight-green",
  blue: "bg-reader-highlight-blue",
  rose: "bg-reader-highlight-rose",
  none: "border-reader-muted bg-transparent after:m-auto after:block after:size-reader-compact-gap after:rounded-full after:border-standard after:border-solid after:border-reader-muted control-hover:border-danger control-hover:after:border-danger",
};
const paletteFocusClass =
  "keyboard-navigation:focus-visible:outline-2 keyboard-navigation:focus-visible:outline-solid keyboard-navigation:focus-visible:outline-reader-focus keyboard-navigation:focus-visible:outline-offset-2";

function paletteChoiceLabel(
  choice: HighlightPaletteChoice,
  hasAttachedNote: boolean,
  existingHighlight: boolean,
): string {
  if (choice !== "none") return `${choice} highlight`;
  if (hasAttachedNote) return "No color — remove highlight and attached note";
  if (existingHighlight) return "No color — remove highlight";
  return "No color";
}

export const ReaderHighlightPalette = forwardRef<HTMLDivElement, ReaderHighlightPaletteProps>(
  function ReaderHighlightPalette(
    {
      allowAnnotations = true,
      anchorRect,
      busy,
      defineAvailable = false,
      defineBusy = false,
      defineLabel = "Define",
      defineUnavailableReason,
      hasAttachedNote = false,
      noteActionLabel,
      onChoose,
      onDismiss,
      onDefine = () => undefined,
      onNote,
      selectedColor,
      viewportRect,
    },
    forwardedRef,
  ) {
    const elementRef = useRef<HTMLDivElement | null>(null);
    const [size, setSize] = useState({ height: 0, width: 0 });
    const dismissal = useReaderSideSurfaceDismiss(
      (restoreFocus = true) => {
        onDismiss(restoreFocus);
        return true;
      },
      true,
      "highlight-palette",
    );
    const assignRef = useCallback(
      (node: HTMLDivElement | null) => {
        elementRef.current = node;
        if (typeof forwardedRef === "function") forwardedRef(node);
        else if (forwardedRef) forwardedRef.current = node;
      },
      [forwardedRef],
    );

    useTransientSurfaceOwnership({
      closeOnModalOpen: !dismissal.readerOwned,
      dismissOnOutsidePointer: true,
      elementRef,
      kind: "popover",
      onDismiss: (reason) =>
        reason === "escape" ? dismissal.requestDismissal() : onDismiss(false),
    });

    useLayoutEffect(() => {
      const element = elementRef.current;
      if (!element) return;
      const measure = () => {
        const bounds = normalizeClientRect(element.getBoundingClientRect());
        if (bounds) setSize({ height: bounds.height, width: bounds.width });
      };
      measure();
      if (typeof ResizeObserver === "undefined") return;
      const observer = new ResizeObserver(measure);
      observer.observe(element);
      return () => observer.disconnect();
    }, []);

    const position = placeHighlightPalette(anchorRect, viewportRect, size);
    if (!position) return null;
    const existingHighlight = selectedColor !== undefined;

    function moveMenuFocus(event: ReactKeyboardEvent<HTMLDivElement>) {
      if (!["ArrowDown", "ArrowLeft", "ArrowRight", "ArrowUp", "End", "Home"].includes(event.key)) {
        return false;
      }
      const items = Array.from(
        event.currentTarget.querySelectorAll<HTMLButtonElement>(
          '[role="menuitem"], [role="menuitemradio"]',
        ),
      ).filter((item) => !item.disabled);
      if (items.length === 0) return false;
      const currentIndex = items.indexOf(document.activeElement as HTMLButtonElement);
      const nextIndex =
        event.key === "Home"
          ? 0
          : event.key === "End"
            ? items.length - 1
            : event.key === "ArrowRight" || event.key === "ArrowDown"
              ? (Math.max(currentIndex, -1) + 1) % items.length
              : (currentIndex <= 0 ? items.length : currentIndex) - 1;
      event.preventDefault();
      event.stopPropagation();
      items[nextIndex]?.focus();
      return true;
    }

    return (
      <div
        ref={assignRef}
        aria-label={allowAnnotations ? "Highlight color" : "Text selection"}
        className={cn(
          menuSurfaceClassName,
          "fixed z-12 flex min-w-0 items-center gap-control-gap-compact bg-reader-surface p-menu-item-block text-reader-text",
        )}
        data-placement={position.placement}
        data-reader-highlight-palette=""
        data-reader-ignore-shortcuts
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          moveMenuFocus(event);
        }}
        role="menu"
        style={{ left: position.left, top: position.top }}
      >
        {allowAnnotations
          ? PALETTE_OPTIONS.map((choice) => {
              const choiceLabel = paletteChoiceLabel(choice, hasAttachedNote, existingHighlight);
              return (
                <Tooltip content={choiceLabel} key={choice}>
                  <Button
                    aria-checked={choice === selectedColor}
                    aria-label={choiceLabel}
                    className={cn(
                      "size-control-compact cursor-pointer rounded-full border-2 border-solid border-transparent p-0 aria-checked:border-reader-strong",
                      choice !== "none" && "control-hover:border-reader-strong",
                      paletteChoiceClass[choice],
                      paletteFocusClass,
                    )}
                    data-color={choice}
                    data-reader-inset-focus=""
                    disabled={busy}
                    onClick={() => onChoose(choice)}
                    role="menuitemradio"
                    size={null}
                    type="button"
                    variant={null}
                  />
                </Tooltip>
              );
            })
          : null}
        {allowAnnotations ? (
          <span
            aria-hidden="true"
            className="mx-control-inset h-reader-highlight-divider w-px bg-reader-line"
          />
        ) : null}
        <IconButton
          disabled={defineBusy || !defineAvailable}
          disabledReason={!defineAvailable ? defineUnavailableReason : undefined}
          label={defineLabel}
          onClick={onDefine}
          role="menuitem"
          size="compact"
          tooltip={defineLabel}
        >
          <BookOpenText />
        </IconButton>
        {allowAnnotations ? (
          <Tooltip content={noteActionLabel}>
            <Button
              aria-label={noteActionLabel}
              className={cn(
                "grid size-control-compact cursor-pointer place-items-center rounded-full border-0 border-none border-current bg-transparent p-0 text-reader-muted control-hover:bg-reader-highlight-note-hover control-hover:text-reader-strong",
                paletteFocusClass,
              )}
              data-reader-inset-focus=""
              disabled={busy}
              onClick={onNote}
              role="menuitem"
              size={null}
              type="button"
              variant={null}
            >
              <span aria-hidden="true" className="icon-slot">
                <NotebookPen />
              </span>
            </Button>
          </Tooltip>
        ) : null}
      </div>
    );
  },
);
