import { ArrowRight } from "lucide-react";

import { Button } from "../../components/Button";
import type { ReadonlyBook } from "../../types/book";
import { bookTitle } from "../../utils/bookDisplay";
import { readerSurfaceButtonClass } from "./readerPresentationStyles";

type ReaderNextVolumePromptProps = {
  book: ReadonlyBook;
  onOpen: () => void;
};

export function ReaderNextVolumePrompt({ book, onOpen }: ReaderNextVolumePromptProps) {
  const title = bookTitle(book);
  const volume = book.sourceMetadata?.volume?.trim();

  return (
    <aside
      aria-label="Next volume"
      className="absolute bottom-reader-float-inset left-1/2 z-6 flex w-reader-next-volume min-w-0 -translate-x-1/2 items-center justify-between gap-reader-float-inset rounded-menu border-standard border-solid border-reader-next-volume-line bg-reader-overlay-subtle py-empty-text pr-reader-next-volume-end pl-reader-inset text-reader-text shadow-app-card page-short:bottom-reader-compact-gap page-mobile:flex-col page-mobile:items-stretch page-mobile:gap-reader-compact-gap"
      data-reader-next-volume
    >
      <div className="grid min-w-0 gap-reader-copy">
        <span className="truncate text-reader-caption font-semibold tracking-field-label text-reader-muted uppercase">
          {volume ? `Next volume · ${volume}` : "Next volume"}
        </span>
        <strong
          className="truncate text-reader-meta font-semibold text-reader-strong"
          title={title}
        >
          {title}
        </strong>
      </div>
      <Button
        className={`${readerSurfaceButtonClass} flex-none control-hover:border-reader-next-volume-hover control-hover:bg-reader-surface-hover control-active:control-hover:border-reader-next-volume-hover control-active:control-hover:bg-reader-surface-hover [&:hover[aria-disabled=true]]:border-reader-next-volume-hover [&:hover[aria-disabled=true]]:bg-reader-surface-hover page-mobile:w-full`}
        disabled={Boolean(book.isFileMissing)}
        disabledReason={book.isFileMissing ? "The EPUB file is missing." : undefined}
        icon={<ArrowRight aria-hidden="true" />}
        onClick={onOpen}
        size="standard"
        variant="secondary"
      >
        Open next volume
      </Button>
    </aside>
  );
}
