import { ArrowUpRight } from "lucide-react";
import { Button } from "@/components/ui/button";
import { landingLinks } from "./content";

export function DownloadAction() {
  return (
    <Button
      asChild
      size="lg"
      className="relative overflow-hidden min-h-12 w-56 max-w-full gap-2.5 text-landing-button-foreground shadow-landing-button"
    >
      <a data-download="" href={landingLinks.installer}>
        <span aria-hidden="true" className="download-glow" />
        <svg aria-hidden="true" viewBox="0 0 24 24" className="size-4 fill-current">
          <path d="M2.25 5.05 10.45 3.9v7.25h-8.2V5.05Zm9.3-1.32 10.2-1.45v8.87h-10.2V3.73ZM2.25 12.45h8.2v7.25l-8.2-1.15v-6.1Zm9.3 0h10.2v8.87l-10.2-1.45v-7.42Z" />
        </svg>
        <span>Download for Windows</span>
      </a>
    </Button>
  );
}

export function DownloadActions({ closing = false }: { closing?: boolean }) {
  return (
    <div data-enter={closing ? undefined : ""} className="flex flex-col items-center gap-3">
      <DownloadAction />
      <a
        href={closing ? landingLinks.releases : landingLinks.installation}
        target={closing ? "_blank" : undefined}
        rel={closing ? "noopener noreferrer" : undefined}
        className="inline-flex min-h-11 w-56 max-w-full items-center justify-center gap-2 text-sm font-semibold text-content-subtle motion-safe:transition-colors motion-safe:duration-300 hover:text-content-strong focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus-ring"
      >
        {closing ? "View all releases" : "View installation guide"}
        <ArrowUpRight aria-hidden="true" className="size-3" />
      </a>
    </div>
  );
}
