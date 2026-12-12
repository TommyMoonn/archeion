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
import { useLandingMotion } from "./useLandingMotion";

export function LandingPage() {
  const [menuOpen, setMenuOpen] = useState(false);
  const main = useRef<HTMLElement>(null);
  const motion = useLandingMotion();
  useEffect(() => {
    if (!motion || !main.current || !("IntersectionObserver" in window)) return;
    const animations = new Set<Animation>();
    const observer = new IntersectionObserver((entries) => {
      for (const { target, isIntersecting } of entries) {
        if (!isIntersecting) continue;
        observer.unobserve(target);
        const animation = target.animate(
          [
            { opacity: 0.5, transform: "translateY(16px)" },
            { opacity: 1, transform: "translateY(0)" },
          ],
          { duration: 550, easing: "cubic-bezier(.22,1,.36,1)" },
        );
        animations.add(animation);
        animation.onfinish = () => animations.delete(animation);
      }
    });
    main.current.querySelectorAll(":scope > section").forEach((section) => {
      if (section.getBoundingClientRect().top >= window.innerHeight) observer.observe(section);
    });
    return () => {
      observer.disconnect();
      animations.forEach((animation) => animation.cancel());
    };
  }, [motion]);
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
