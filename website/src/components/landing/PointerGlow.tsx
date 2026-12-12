import { useEffect, useRef } from "react";

export function PointerGlow() {
  const glow = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const light = glow.current;
    if (!light) return;
    const media = matchMedia(
      "(prefers-reduced-motion: no-preference) and (hover: hover) and (pointer: fine)",
    );
    let frame = 0;
    let active: HTMLElement | null = null;
    let latest: PointerEvent | null = null;

    const clearTarget = () => {
      if (!active) return;
      active.style.removeProperty("transform");
      active.querySelector<HTMLElement>(".download-glow")?.style.removeProperty("transform");
      active = null;
    };
    const reset = () => {
      cancelAnimationFrame(frame);
      frame = 0;
      latest = null;
      clearTarget();
      light.style.removeProperty("transform");
    };
    const draw = () => {
      frame = 0;
      if (!latest) return;
      const { clientX, clientY, target } = latest;
      const next =
        target instanceof Element
          ? target.closest<HTMLElement>("[data-download], [data-tilt]")
          : null;
      const bounds = next?.getBoundingClientRect();
      if (active !== next) clearTarget();
      light.style.transform = `translate3d(${clientX}px, ${clientY}px, 0)`;
      if (!next || !bounds) return;
      active = next;
      const x = (clientX - bounds.left) / bounds.width - 0.5;
      const y = (clientY - bounds.top) / bounds.height - 0.5;
      if (next.hasAttribute("data-tilt")) {
        next.style.transform = `perspective(1600px) translateY(-2px) rotateX(${-y * 0.7}deg) rotateY(${x * 0.7}deg)`;
      } else {
        next.style.transform = `translate(${x * 5}px, ${y * 4}px)`;
        const highlight = next.querySelector<HTMLElement>(".download-glow");
        if (highlight)
          highlight.style.transform = `translate(${clientX - bounds.left}px, ${clientY - bounds.top}px)`;
      }
    };
    const move = (event: PointerEvent) => {
      if (!media.matches || event.pointerType !== "mouse") return;
      latest = event;
      if (!frame) frame = requestAnimationFrame(draw);
    };
    const controller = new AbortController();
    const { signal } = controller;
    window.addEventListener("pointermove", move, { passive: true, signal });
    window.addEventListener("blur", reset, { signal });
    window.addEventListener("pagehide", reset, { signal });
    window.addEventListener("scroll", clearTarget, { passive: true, signal });
    document.documentElement.addEventListener("pointerleave", reset, { signal });
    media.addEventListener("change", reset, { signal });
    return () => {
      controller.abort();
      reset();
    };
  }, []);
  return <div ref={glow} aria-hidden="true" className="landing-pointer-glow" />;
}
