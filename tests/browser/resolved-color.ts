import type { Locator } from "@playwright/test";

export function resolvedColor(scope: Locator, value: string) {
  return scope.evaluate((element, value) => {
    const probe = document.createElement("span");
    probe.style.forcedColorAdjust = "none";
    probe.style.color = value;
    element.append(probe);
    try {
      return getComputedStyle(probe).color;
    } finally {
      probe.remove();
    }
  }, value);
}
