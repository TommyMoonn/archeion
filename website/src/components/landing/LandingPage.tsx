import { HtmlClassNameProvider } from "@docusaurus/theme-common";
import { useEffect, useRef, useState } from "react";
import { LandingHeader } from "./LandingHeader";
import { HeroSection } from "./HeroSection";
import { ProductPreview } from "./ProductPreview";
import { LibrarySection } from "./LibrarySection";
import { ReaderSection } from "./ReaderSection";
import { ArchiveSection } from "./ArchiveSection";
import { DownloadSection } from "./DownloadSection";
import { LandingFooter } from "./LandingFooter";
import { PointerGlow } from "./PointerGlow";

export function LandingPage() {
  const [menuOpen, setMenuOpen] = useState(false);
  const main = useRef<HTMLElement>(null);
  useEffect(() => {
    const root = main.current;
    if (!root || !("IntersectionObserver" in window)) return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const { target, isIntersecting } of entries) {
          if (!isIntersecting) continue;
          target.classList.remove("awaiting-entry");
          observer.unobserve(target);
        }
      },
      { rootMargin: "0px 0px -10% 0px" },
    );
    const sections = root.querySelectorAll("[data-reveal]");
    const prepare = () => {
      sections.forEach((section) => {
        section.classList.add("awaiting-entry");
        observer.observe(section);
      });
    };
    prepare();
    const suspend = () => {
      root.classList.add("landing-suspended");
      // Resolve the disabled animation before the browser freezes the page.
      root.getAnimations({ subtree: true });
    };
    const restore = (event: PageTransitionEvent) => {
      if (!event.persisted) return;
      root.classList.remove("landing-suspended");
      prepare();
    };
    window.addEventListener("pagehide", suspend);
    window.addEventListener("pageshow", restore);
    return () => {
      window.removeEventListener("pagehide", suspend);
      window.removeEventListener("pageshow", restore);
      observer.disconnect();
    };
  }, []);
  return (
    <HtmlClassNameProvider
      className={
        menuOpen ? "motion-safe:scroll-smooth overflow-hidden" : "motion-safe:scroll-smooth"
      }
    >
      <div
        data-landing=""
        data-theme="dark"
        className="min-h-screen bg-surface font-sans leading-[1.55] text-content antialiased [&_a]:no-underline"
      >
        <PointerGlow />
        <LandingHeader open={menuOpen} setOpen={setMenuOpen} />
        <main
          ref={main}
          id="main"
          tabIndex={-1}
          inert={menuOpen}
          className="scroll-mt-22 landing-mobile:scroll-mt-18"
        >
          <span
            id="main-content"
            tabIndex={-1}
            className="block scroll-mt-22 landing-mobile:scroll-mt-18"
          />
          <HeroSection />
          <ProductPreview />
          <LibrarySection />
          <ReaderSection />
          <ArchiveSection />
          <DownloadSection />
        </main>
        <div inert={menuOpen}>
          <LandingFooter />
        </div>
      </div>
    </HtmlClassNameProvider>
  );
}
