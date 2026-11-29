import type { Page } from "@playwright/test";

export async function waitForLibraryFixture(page: Page) {
  await page.waitForFunction(() => {
    const state = window.uiStabilityState?.();
    return (
      state?.route === "library" &&
      state.ready &&
      !document.documentElement.hasAttribute("data-appearance-pending")
    );
  });
}
