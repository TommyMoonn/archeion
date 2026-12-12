import { cn } from "@/lib/utils";
import { Archive, BookOpen, Bookmark, FileText, Folder, Search } from "lucide-react";
import { DownloadActions } from "./DownloadAction";

const decorations = [
  {
    Icon: BookOpen,
    position: "top-[20%] left-[clamp(32px,8vw,112px)]",
  },
  {
    Icon: Bookmark,
    position: "top-[17%] right-[clamp(36px,9vw,128px)]",
  },
  {
    Icon: FileText,
    position: "bottom-[14%] left-[clamp(28px,6vw,88px)]",
  },
  {
    Icon: Folder,
    position: "bottom-[13%] right-[clamp(32px,7vw,100px)]",
  },
  {
    Icon: Archive,
    position: "top-[57%] left-[clamp(90px,25vw,360px)]",
  },
  {
    Icon: Search,
    position: "top-[57%] right-[clamp(90px,25vw,360px)]",
  },
];

export function HeroSection() {
  return (
    <section
      id="top"
      tabIndex={-1}
      aria-labelledby="hero-title"
      className="landing-hero relative isolate scroll-mt-17 landing-mobile:scroll-mt-16 overflow-hidden pt-19 pb-12 text-center landing-mobile:pt-15 landing-mobile:pb-8"
    >
      <div
        aria-hidden="true"
        className="landing-icons pointer-events-none absolute inset-0 hidden overflow-hidden text-landing-decoration landing-effects:block"
      >
        {decorations.map(({ Icon, position }, index) => (
          <span
            key={index}
            className={cn("absolute grid place-items-center opacity-[.34]", position)}
          >
            <Icon className="size-10" strokeWidth={1.5} />
          </span>
        ))}
      </div>
      <div className="relative mx-auto w-landing-content max-w-landing-copy landing-tablet:w-landing-tablet landing-mobile:w-landing-mobile landing-tiny:w-landing-narrow">
        <h1
          id="hero-title"
          data-enter=""
          className="mx-auto mb-0 max-w-landing-title font-display text-landing-hero landing-mobile:max-w-landing-title-mobile landing-mobile:text-landing-hero-mobile text-balance font-normal tracking-display text-content-strong"
        >
          The EPUB library for Windows.
        </h1>
        <p
          data-enter=""
          className="mx-auto mt-4.5 mb-6 max-w-landing-lead text-lead landing-mobile:max-w-landing-lead-mobile landing-mobile:text-base landing-mobile:leading-[1.65] text-content-muted"
        >
          Open an existing folder of EPUBs to browse, search, organize, and read your books.
        </p>
        <DownloadActions />
      </div>
    </section>
  );
}
