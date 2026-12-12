import { Copy } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useDocsClipboard } from "./useDocsClipboard";
import useIsBrowser from "@docusaurus/useIsBrowser";

export function DocsArticleHeader({ title }: { title: string }) {
  const { copyPage } = useDocsClipboard();
  const isBrowser = useIsBrowser();
  return (
    <header className="mb-6 flex flex-wrap items-center justify-between gap-3">
      <h1 className="m-0 font-docs text-docs-title font-normal tracking-display text-balance wrap-anywhere text-content-strong docs-narrow:text-docs-title-mobile">
        {title}
      </h1>
      <Button
        data-copy-exclude
        variant="outline"
        size="sm"
        onClick={(event) => copyPage(event.currentTarget)}
        disabled={!isBrowser}
        className={`h-auto min-h-9 max-w-full shrink-0 bg-control text-caption font-normal whitespace-normal docs-narrow:min-h-7.5 pointer-coarse:min-h-11 pointer-coarse:min-w-11 docs-narrow:pointer-coarse:min-h-11 ${isBrowser ? "" : "invisible"}`}
      >
        <Copy aria-hidden="true" className="size-3.25" />
        Copy page
      </Button>
    </header>
  );
}
