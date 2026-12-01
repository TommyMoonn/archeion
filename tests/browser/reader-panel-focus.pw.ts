import { installAnimationWaits } from "./animation-waits";
import { expect, test, type Page } from "@playwright/test";

async function forcedSystemColors(page: Page) {
  return page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.forcedColorAdjust = "none";
    document.body.append(probe);
    const resolve = (name: string) => {
      probe.style.color = name;
      return getComputedStyle(probe).color;
    };
    const colors = {
      buttonText: resolve("ButtonText"),
      canvas: resolve("Canvas"),
      canvasText: resolve("CanvasText"),
      highlight: resolve("Highlight"),
    };
    probe.remove();
    return colors;
  });
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(installAnimationWaits);
});

test.beforeEach(async ({ page }) => {
  await page.goto("/tests/browser/fixtures/reader-drawers.html");
  await expect.poll(() => page.evaluate(() => window.readerInteractions?.ready())).toBe(true);
});

test("a cold panel owns focus immediately and Search receives it when ready", async ({ page }) => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/src/features/reader/ReaderSearchPanel.tsx", async (route) => {
    await gate;
    await route.continue();
  });
  await page.getByRole("button", { name: "Search", exact: true }).click();
  try {
    await expect(page.locator("[data-reader-panel]")).toBeFocused();
  } finally {
    release();
  }
  await expect(
    page.getByRole("searchbox", { name: "Find text in book", exact: true }),
  ).toBeFocused();
});

test("a late module does not take focus from a newer toolbar action", async ({ page }) => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/src/features/reader/ReaderSearchPanel.tsx", async (route) => {
    await gate;
    await route.continue();
  });
  await page.getByRole("button", { name: "Search", exact: true }).click();
  const appearance = page.getByRole("button", { name: "Appearance", exact: true });
  await appearance.focus();
  release();
  await expect(page.locator("[data-readiness]")).toHaveAttribute("data-readiness", "idle");
  await expect(appearance).toBeFocused();
});

test("Tab stays in the active drawer and close restores its current toolbar trigger", async ({
  page,
}) => {
  await page.getByRole("button", { name: "Search", exact: true }).click();
  const input = page.getByRole("searchbox", { name: "Find text in book", exact: true });
  const close = page.getByRole("button", { name: "Close Find in Book", exact: true });
  await expect(input).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(close).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(input).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Search", exact: true })).toBeFocused();
  await expect(page.locator("[data-reader-drawer]")).toHaveCount(0);
});

test("keyboard chapter traversal preserves the current location and nested title layout", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 500 });
  await page.goto("/tests/browser/fixtures/reader-drawers.html?chapters");
  await page.evaluate(() => {
    document.documentElement.dataset.focusPresentation = "keyboard-navigation";
    document.documentElement.style.fontSize = "150%";
  });
  const trigger = page.getByRole("button", { name: "Navigation", exact: true });
  await trigger.focus();
  await page.keyboard.press("Enter");
  const search = page.getByRole("searchbox", { name: "Search chapters" });
  await expect(search).toBeFocused();
  const chapters = page.getByRole("navigation", { name: "Book chapters" });
  const current = chapters.getByRole("button", { name: "Chapter 1", exact: true });
  const nested = chapters.getByRole("button", { name: /^Chapter 2 LongChapterTitle/ });
  await expect(current).toHaveAttribute("aria-current", "location");
  await expect(current).toHaveCSS("padding-left", "12px");
  await expect(nested).toHaveCSS("padding-left", "30px");
  await expect.poll(() => nested.evaluate((row) => row.clientHeight)).toBeGreaterThan(38);
  expect(await nested.evaluate((row) => row.scrollWidth <= row.clientWidth)).toBe(true);

  await page.keyboard.press("Tab");
  await expect(current).toBeFocused();
  await expect(current).toHaveCSS("outline-style", "solid");
  await expect(current).toHaveCSS("outline-width", "2px");
  await expect(current).toHaveCSS("outline-offset", "-2px");
  await page.keyboard.press("Tab");
  await expect(nested).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(chapters).toHaveCount(0);
  await expect(trigger).toBeFocused();
});

test("the current chapter has the row hover fill until keyboard focus takes precedence", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/tests/browser/fixtures/reader-drawers.html?chapters");
  await page.evaluate(() => {
    document.documentElement.dataset.focusPresentation = "keyboard-navigation";
    document.documentElement.dataset.motion = "off";
  });
  const trigger = page.getByRole("button", { name: "Navigation", exact: true });
  await trigger.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("searchbox", { name: "Search chapters" })).toBeFocused();
  const chapters = page.getByRole("navigation", { name: "Book chapters" });
  const current = chapters.getByRole("button", { name: "Chapter 1", exact: true });
  const other = chapters.getByRole("button", { name: "Chapter 3", exact: true });
  const restingFill = await current.evaluate((row) => getComputedStyle(row).backgroundColor);
  await other.hover();
  const hoverFill = await other.evaluate((row) => getComputedStyle(row).backgroundColor);
  expect(hoverFill).not.toBe(restingFill);
  await current.hover();
  await expect(current).toHaveCSS("background-color", hoverFill);
  await page.keyboard.press("Tab");
  await expect(current).toBeFocused();
  await expect(current).toHaveCSS("outline-width", "2px");
  await expect(current).not.toHaveCSS("background-color", hoverFill);
  await page.emulateMedia({ forcedColors: "active" });
  const { buttonText } = await forcedSystemColors(page);
  await expect(current).toHaveCSS("color", buttonText);
});

test("forced colors keep the active search match and keyboard focus visible", async ({ page }) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/tests/browser/fixtures/reader-drawers.html?result");
  await page.evaluate(() => {
    document.documentElement.dataset.focusPresentation = "keyboard-navigation";
  });
  const trigger = page.getByRole("button", { name: "Search", exact: true });
  await trigger.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("searchbox", { name: "Find text in book" })).toBeFocused();
  const results = page.getByRole("list", { name: "Search results" });
  const result = results.getByRole("button", { name: /Chapter 1.*fixture/ });
  const emphasis = results.getByText("fixture", { exact: true });
  const { buttonText, highlight } = await forcedSystemColors(page);
  await expect(result).toHaveAttribute("aria-current", "true");
  await expect(emphasis).toHaveCSS("background-color", highlight);
  await expect(emphasis).toHaveCSS("box-shadow", "none");
  await result.hover();
  await page.keyboard.press("Tab");
  await expect(result).toBeFocused();
  await expect(result).toHaveCSS("outline-color", highlight);
  await expect(result).toHaveCSS("outline-style", "solid");
  await expect(result).toHaveCSS("outline-offset", "-2px");
  await expect(result).toHaveCSS("color", buttonText);
});

test("a failed chapter destination keeps the Reader canvas colors in forced colors", async ({
  page,
}) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/tests/browser/fixtures/reader-drawers.html?chapters&fail-navigation");
  await page.getByRole("button", { name: "Navigation", exact: true }).click();
  const panel = page.getByRole("complementary", { name: "Book navigation" });
  const chapters = panel.getByRole("navigation", { name: "Book chapters" });
  await chapters.getByRole("button", { name: /^Chapter 2 LongChapterTitle/ }).click();
  const alert = panel.getByRole("alert");
  await expect(alert).toHaveText("That destination could not be opened.");
  const { canvas, canvasText } = await forcedSystemColors(page);
  await expect(alert).toHaveCSS("background-color", canvas);
  await expect(alert).toHaveCSS("color", canvasText);
  await expect(alert).toHaveCSS("border-top-color", canvasText);
  await expect(chapters.getByRole("button", { name: "Chapter 1", exact: true })).toHaveAttribute(
    "aria-current",
    "location",
  );
});

for (const mode of ["continuous", "paged"] as const) {
  for (const width of [1100, 390]) {
    test(`${mode} ${width}px: switching during entrance keeps one shell, width, location and latest focus`, async ({
      page,
    }, testInfo) => {
      await page.setViewportSize({ width, height: 800 });
      await page.evaluate(async (mode) => {
        await window.readerInteractions.open("long-spine", mode);
        await window.readerDrawer.warmPanels();
        document.documentElement.dataset.motion = "on";
      }, mode);
      await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
      await expect
        .poll(() => page.evaluate(() => window.readerInteractions.location()))
        .not.toBeNull();
      const evidence = await page.evaluate(async () => {
        const stage = document.querySelector(".epub-container")!;
        const before = {
          stage: stage.getBoundingClientRect().toJSON(),
          cfi: window.readerInteractions.location(),
          resizes: window.readerDrawer.resizeCalls(),
        };
        window.readerDrawer.show("navigation");
        const drawer = document.querySelector("[data-reader-drawer]")!;
        const entry = await window.animationWaits.acquire(drawer);
        entry.pause();
        entry.currentTime = Number(entry.effect!.getTiming().duration) * 0.4;
        const samples = [];
        for (const kind of [
          "search",
          "settings",
          "annotations",
          "navigation",
          "search",
          "settings",
          "annotations",
        ] as const) {
          window.readerDrawer.show(kind);
          await new Promise(requestAnimationFrame);
          const panel = document.querySelector<HTMLElement>("[data-reader-panel]")!;
          samples.push({
            sameShell: drawer === document.querySelector("[data-reader-drawer]"),
            sameAnimation: entry === drawer.getAnimations()[0],
            time: entry.currentTime,
            width: drawer.getBoundingClientRect().width,
            stage: stage.getBoundingClientRect().toJSON(),
            cfi: window.readerInteractions.location(),
            resizes: window.readerDrawer.resizeCalls(),
            focusedPanel: panel.contains(document.activeElement),
            label: panel.getAttribute("aria-label"),
            pressed: [...document.querySelectorAll("nav button[aria-expanded=true]")].map(
              (button) => button.textContent,
            ),
          });
        }
        entry.play();
        return { before, samples };
      });
      const first = evidence.samples[0];
      for (const sample of evidence.samples) {
        expect(sample.sameShell).toBe(true);
        expect(sample.sameAnimation).toBe(true);
        expect(sample.time).toBe(first.time);
        expect(sample.width).toBe(first.width);
        expect(sample.stage).toEqual(evidence.before.stage);
        expect(sample.cfi).toBe(evidence.before.cfi);
        expect(sample.resizes).toBe(evidence.before.resizes);
        expect(sample.focusedPanel).toBe(true);
        expect(sample.pressed).toHaveLength(1);
      }
      expect(evidence.samples.at(-1)?.label).toBe("Annotations");
      expect(evidence.samples.at(-1)?.pressed).toEqual(["Annotations"]);
      await expect(page.locator("[data-reader-drawer]")).toHaveAttribute("data-state", "open");
      await page.screenshot({ path: testInfo.outputPath("switched-drawer.png") });
      await testInfo.attach("switch-geometry", {
        body: JSON.stringify(evidence),
        contentType: "application/json",
      });
      await page.getByRole("button", { name: "Search", exact: true }).click();
      await expect(page.getByRole("searchbox", { name: "Find text in book" })).toBeFocused();
      await expect(page.locator("[data-reader-drawer]")).toHaveAttribute("data-state", "open");
      expect(
        await page
          .locator("[data-reader-drawer]")
          .evaluate((element) => element.getAnimations().length),
      ).toBe(0);
    });
  }
}

test("the open drawer blocks book focus, wheel, page keys and backdrop click-through", async ({
  page,
}) => {
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await expect(page.getByRole("searchbox", { name: "Find text in book" })).toBeFocused();
  await expect(page.locator(".epub-viewer__stage")).toHaveAttribute("inert", "");
  const before = await page.evaluate(() => ({
    cfi: window.readerInteractions.location(),
    keys: window.readerInteractions.keys(),
    top: document.querySelector(".epub-container")!.scrollTop,
  }));
  await page.mouse.move(100, 300);
  await page.mouse.wheel(0, 500);
  await page.keyboard.press("PageDown");
  await page.keyboard.press("ArrowRight");
  await page.getByRole("button", { name: "Close Find in Book" }).focus();
  await page.keyboard.press("Shift+Tab");
  await expect(page.getByRole("searchbox", { name: "Find text in book" })).toBeFocused();
  await page.mouse.click(100, 300);
  await expect(page.locator("[data-reader-drawer]")).toHaveCount(0);
  await expect(page.locator(".epub-viewer__stage")).not.toHaveAttribute("inert");
  expect(
    await page.evaluate(() => ({
      cfi: window.readerInteractions.location(),
      keys: window.readerInteractions.keys(),
      top: document.querySelector(".epub-container")!.scrollTop,
    })),
  ).toEqual(before);
});

test("an export menu consumes one Escape or outside gesture before Annotations", async ({
  page,
}) => {
  await page.getByRole("button", { name: "Annotations", exact: true }).click();
  const panel = page.getByRole("complementary", { name: "Annotations" });
  const trigger = panel.getByRole("button", { name: "Export annotations" });
  const menu = panel.getByRole("menu", { name: "Export annotations" });
  const originalBounds = await trigger.boundingBox();
  await trigger.focus();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Export Markdown" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Export JSON" })).toBeFocused();
  expect(await trigger.boundingBox()).toEqual(originalBounds);
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await expect(panel).toBeVisible();
  await trigger.press("ArrowDown");
  await page.keyboard.press("Tab");
  await expect(menu).toHaveCount(0);
  await expect(panel.getByRole("button", { name: "Close annotations" })).toBeFocused();
  await trigger.click();
  await expect(menu).toBeVisible();
  await page.mouse.click(100, 300);
  await expect(menu).toHaveCount(0);
  await expect(panel).toBeVisible();
  await page.mouse.click(100, 300);
  await expect(page.locator("[data-reader-drawer]")).toHaveCount(0);
});

test("annotation recolor and row actions dismiss in order before the drawer", async ({ page }) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/tests/browser/fixtures/reader-drawers.html?annotations");
  const drawerTrigger = page.getByRole("button", { name: "Annotations", exact: true });
  await drawerTrigger.click();
  const panel = page.getByRole("complementary", { name: "Annotations" });
  const rowTrigger = panel.getByRole("button", { name: "Actions for Highlight" });
  await rowTrigger.press("Enter");
  const menu = panel.getByRole("menu", { name: "", exact: true });
  const { buttonText } = await forcedSystemColors(page);
  await expect(menu.getByRole("menuitem", { name: "Remove highlight" })).toHaveCSS(
    "color",
    buttonText,
  );
  const recolor = menu.getByRole("menuitem", { name: "Recolor highlight" });
  await recolor.press("Enter");
  const rose = menu.getByRole("menuitemradio", { name: "Rose" });
  await expect(rose).toHaveAttribute("aria-checked", "true");
  await expect(rose).toBeFocused();
  await page.keyboard.press("Home");
  await expect(menu.getByRole("menuitemradio", { name: "Yellow" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(recolor).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(rowTrigger).toBeFocused();
  await expect(menu).toHaveCount(0);
  await expect(panel).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(drawerTrigger).toBeFocused();
});

test("pressed annotation menu items keep the independent Reader palette", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/reader-drawers.html?annotations");
  const palette = await page.locator("#drawer-root .reader-page").evaluate((node) => {
    document.documentElement.dataset.appTheme = "dark";
    (node as HTMLElement).dataset.readerTheme = "sepia";
    const probe = document.createElement("span");
    node.append(probe);
    probe.style.color = "var(--reader-strong)";
    const strong = getComputedStyle(probe).color;
    probe.style.color = "var(--reader-danger)";
    const danger = getComputedStyle(probe).color;
    probe.remove();
    return { strong, danger };
  });
  await page.getByRole("button", { name: "Annotations", exact: true }).click();
  const panel = page.getByRole("complementary", { name: "Annotations" });
  await panel.getByRole("button", { name: "Actions for Highlight" }).click();
  const recolor = panel.getByRole("menuitem", { name: "Recolor highlight" });
  const remove = panel.getByRole("menuitem", { name: "Remove highlight" });
  for (const [item, color] of [
    [recolor, palette.strong],
    [remove, palette.danger],
  ] as const) {
    await item.hover();
    await page.mouse.down();
    await expect(item).toHaveCSS("color", color);
    await page.mouse.move(2, 2);
    await page.mouse.up();
  }
  await recolor.focus();
  await page.keyboard.down(" ");
  await expect(recolor).toHaveCSS("color", palette.strong);
  await page.keyboard.up(" ");
  await expect(panel.getByRole("menuitemradio", { name: "Rose" })).toBeFocused();
});

test("a narrow annotations drawer preserves note wrapping, selection, and system keyboard focus", async ({
  page,
}) => {
  await page.setViewportSize({ width: 320, height: 700 });
  await page.emulateMedia({ forcedColors: "active", reducedMotion: "reduce" });
  await page.goto("/tests/browser/fixtures/reader-drawers.html?annotations");
  await expect.poll(() => page.evaluate(() => window.readerInteractions?.ready())).toBe(true);
  await page.evaluate(() => {
    document.documentElement.dataset.focusPresentation = "keyboard-navigation";
  });
  const colors = await forcedSystemColors(page);
  await page.getByRole("button", { name: "Annotations", exact: true }).click();
  const panel = page.getByRole("complementary", { name: "Annotations" });
  const current = panel.getByRole("button", { name: "Go to Opening" });
  const detached = panel.getByRole("button", { name: "Go to Highlight" });
  await expect(current).toHaveAttribute("aria-current", "location");
  await expect(detached).toHaveAccessibleDescription("This annotation has no saved location.");

  const note = panel.getByText(/^A long note with a sentence/);
  expect(
    await note.evaluate((node) => {
      const box = node.getBoundingClientRect();
      const lineHeight = Number.parseFloat(getComputedStyle(node).lineHeight);
      return node.scrollHeight > box.height && Math.abs(box.height - lineHeight * 3) < 1;
    }),
  ).toBe(true);

  const detachedActions = panel.getByRole("button", { name: "Actions for Highlight" });
  await detachedActions.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(detached).toBeFocused();
  await expect(detached).toHaveCSS("outline-color", colors.highlight);
  await expect(detached).toHaveCSS("outline-offset", "-2px");

  const bookmarkActions = panel.getByRole("button", { name: "Actions for Opening" });
  await bookmarkActions.focus();
  await page.keyboard.press("Enter");
  await expect(bookmarkActions).toHaveAttribute("aria-expanded", "true");
  await expect(bookmarkActions).toHaveCSS("border-top-color", colors.buttonText);
  await panel.getByRole("menuitem", { name: "Rename bookmark" }).click();
  const label = panel.getByRole("textbox", { name: "Bookmark label" });
  await expect(label).toBeFocused();
  await panel.getByRole("button", { name: "Save bookmark label" }).press("Shift+Tab");
  await expect(label).toBeFocused();
  await expect(label).toHaveCSS("outline-color", colors.highlight);
  await expect(label).toHaveCSS("outline-offset", "2px");
});

for (const motion of ["on", "off", "reduced"] as const) {
  test(`${motion}: keyboard switching survives resize and teardown releases book interaction`, async ({
    page,
  }) => {
    if (motion === "reduced") await page.emulateMedia({ reducedMotion: "reduce" });
    await page.evaluate((motion) => {
      document.documentElement.dataset.motion = motion === "off" ? "off" : "on";
    }, motion);
    const search = page.getByRole("button", { name: "Search", exact: true });
    await search.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("searchbox", { name: "Find text in book" })).toBeFocused();
    const drawer = await page.locator("[data-reader-drawer]").elementHandle();
    await page.setViewportSize({ width: 390, height: 700 });
    await expect(page.locator("[data-reader-panel]")).toHaveCSS("width", "372px");
    await page.getByRole("button", { name: "Appearance", exact: true }).focus();
    await page.keyboard.press("Space");
    await expect(page.getByRole("button", { name: "Close reader settings" })).toBeFocused();
    expect(
      await drawer!.evaluate(
        (element) => element === document.querySelector("[data-reader-drawer]"),
      ),
    ).toBe(true);
    if (motion !== "on")
      expect(await drawer!.evaluate((element) => element.getAnimations().length)).toBe(0);
    await page.evaluate(() => window.readerDrawer.dispose());
    await expect(page.locator("[data-application-transient=reader-panel]")).toHaveCount(0);
    await expect(page.locator(".epub-viewer__stage")).not.toHaveAttribute("inert");
  });
}
