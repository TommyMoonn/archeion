import { useEffect, useState } from "react";
import { useLocation } from "@docusaurus/router";

export function useActiveSection(ids: string[]) {
  const [active, setActive] = useState(ids[0]);
  const { pathname } = useLocation();
  const key = ids.join("\n");
  useEffect(() => {
    const headings = key
      .split("\n")
      .map((id) => document.getElementById(id))
      .filter((heading) => heading !== null);
    let frame = 0;
    let offsets: number[] = [];
    const update = () => {
      frame = 0;
      const first = headings[0];
      if (!first) return;
      if (!offsets.length) {
        const anchor = parseFloat(getComputedStyle(first).scrollMarginTop);
        offsets = headings.map((heading) => heading.getBoundingClientRect().top + scrollY - anchor);
      }
      let current = first;
      for (const [index, offset] of offsets.entries()) {
        if (Math.round(offset) > scrollY) break;
        current = headings[index];
      }
      const root = document.documentElement;
      if (scrollY > 0 && scrollY + innerHeight >= root.scrollHeight - 1)
        current = headings[headings.length - 1] ?? first;
      setActive(current.id);
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    const remeasure = () => {
      offsets = [];
      schedule();
    };
    const observer = new ResizeObserver(remeasure);
    const article = document.querySelector("article");
    if (article) observer.observe(article);
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", remeasure);
    window.addEventListener("hashchange", schedule);
    document.fonts.addEventListener("loadingdone", remeasure);
    schedule();
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", remeasure);
      window.removeEventListener("hashchange", schedule);
      document.fonts.removeEventListener("loadingdone", remeasure);
    };
  }, [key, pathname]);
  return active;
}
