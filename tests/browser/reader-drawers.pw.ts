import { installAnimationWaits } from "./animation-waits";
import { expect, test, type Page } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(installAnimationWaits);
});

type Kind = "navigation" | "search" | "annotations" | "settings";

async function motion(page: Page, action: Kind | "close", count = 24) {
  return page.evaluate(
    async ({ action, count }) => {
      const samples = [];
      const ends: Array<{ state?: string; left: number; right: number }> = [];
      const end = (event: Event) => {
        const target = event.target;
        if (target instanceof HTMLElement && target.matches("[data-reader-drawer]")) {
          const rect = target.getBoundingClientRect();
          ends.push({ state: target.dataset.state, left: rect.left, right: rect.right });
        }
      };
      document.addEventListener("transitionend", end, true);
      const before = {
        stage: document.querySelector(".epub-container")!.getBoundingClientRect().toJSON(),
        resizes: window.readerDrawer.resizeCalls(),
        cfi: window.readerInteractions.location(),
      };
      if (action === "close") window.readerDrawer.close();
      else window.readerDrawer.show(action);
      for (let index = 0; index < count; index++) {
        const panel = document.querySelector<HTMLElement>("[data-reader-panel]");
        const shell = document.querySelector<HTMLElement>("[data-reader-drawer]");
        samples.push({
          panel: panel?.getBoundingClientRect().toJSON() ?? null,
          stage: document.querySelector(".epub-container")!.getBoundingClientRect().toJSON(),
          opacity: panel ? getComputedStyle(panel).opacity : null,
          state: shell?.dataset.state,
          inert: Boolean(panel?.closest("[inert]")),
          resizes: window.readerDrawer.resizeCalls(),
          cfi: window.readerInteractions.location(),
        });
        await new Promise(requestAnimationFrame);
      }
      document.removeEventListener("transitionend", end, true);
      return { before, samples, ends, width: innerWidth };
    },
    { action, count },
  );
}

function stableStage(result: Awaited<ReturnType<typeof motion>>) {
  for (const sample of result.samples) {
    expect(sample.stage).toEqual(result.before.stage);
    expect(sample.resizes).toBe(result.before.resizes);
    expect(sample.cfi).toBe(result.before.cfi);
  }
}

async function holdEntry(page: Page, kind: Kind, fraction: number, playbackRate = 1) {
  return page.evaluate(
    async ({ kind, fraction, playbackRate }) => {
      window.readerDrawer.show(kind);
      const drawer = document.querySelector("[data-reader-drawer]")!;
      const animation = await window.animationWaits.acquire(drawer);
      animation.playbackRate = playbackRate;
      animation.pause();
      animation.currentTime = Number(animation.effect!.getTiming().duration) * fraction;
      return drawer.getBoundingClientRect().toJSON();
    },
    { kind, fraction, playbackRate },
  );
}

test.beforeEach(async ({ page }) => {
  await page.goto("/tests/browser/fixtures/reader-drawers.html");
  await expect.poll(() => page.evaluate(() => window.readerInteractions?.ready())).toBe(true);
  await expect.poll(() => page.evaluate(() => window.readerInteractions.location())).not.toBeNull();
  // This matrix isolates motion as before. Cold module/data readiness has its own delayed-import tests.
  await page.evaluate(() => window.readerDrawer.warmPanels());
  await page.evaluate(() => {
    document.documentElement.dataset.motion = "on";
  });
  let previous = "";
  let stable = 0;
  await expect
    .poll(async () => {
      const value = await page.evaluate(() =>
        JSON.stringify([
          document.querySelector(".epub-container")!.getBoundingClientRect().toJSON(),
          window.readerDrawer.resizeCalls(),
          window.readerInteractions.location(),
        ]),
      );
      stable = value === previous ? stable + 1 : 0;
      previous = value;
      return stable;
    })
    .toBeGreaterThanOrEqual(2);
});

for (const mode of ["continuous", "paged"] as const) {
  for (const direction of ["ltr", "rtl"] as const) {
    for (const width of [1100, 390]) {
      test(`${mode} ${direction} ${width}px: all four drawers travel fully without reflow`, async ({
        page,
      }, testInfo) => {
        await page.setViewportSize({ width, height: 800 });
        await page.evaluate(
          async ({ mode, direction }) => {
            document.documentElement.dir = direction;
            await window.readerInteractions.open("long-spine", mode);
          },
          { mode, direction },
        );
        await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
        await expect
          .poll(() => page.evaluate(() => window.readerInteractions.location()))
          .not.toBeNull();
        await expect
          .poll(() => page.evaluate(() => document.querySelector(".epub-container")!.clientWidth))
          .toBe(width);
        const evidence = [];
        for (const kind of ["navigation", "search", "annotations", "settings"] as const) {
          const entered = await motion(page, kind);
          const first = entered.samples[0].panel!;
          const last = entered.samples.at(-1)!.panel!;
          if (direction === "ltr") {
            expect(first.left).toBeGreaterThanOrEqual(width);
            expect(last.right).toBeCloseTo(width, 0);
          } else {
            expect(first.right).toBeLessThanOrEqual(0);
            expect(last.left).toBeCloseTo(0, 0);
          }
          expect(
            entered.samples.some(
              (sample) =>
                sample.panel && sample.panel.left !== first.left && sample.panel.left !== last.left,
            ),
          ).toBe(true);
          expect(entered.samples.every((sample) => sample.opacity === "1")).toBe(true);
          expect(last.width).toBe(width <= 560 ? width - 18 : 430);
          expect(entered.samples.at(-1)!.state).toBe("open");
          stableStage(entered);
          const exited = await motion(page, "close");
          expect(exited.samples[0].panel).not.toBeNull();
          expect(exited.samples[0].inert).toBe(true);
          expect(exited.samples.at(-1)!.panel).toBeNull();
          const end = exited.ends.find((event) => event.state === "closing")!;
          expect(end).toBeDefined();
          if (direction === "ltr") expect(end.left).toBeCloseTo(width, 0);
          else expect(end.right).toBeCloseTo(0, 0);
          stableStage(exited);
          evidence.push({ kind, entered, exited });
        }
        await testInfo.attach("drawer-geometry", {
          body: JSON.stringify(evidence),
          contentType: "application/json",
        });
      });
    }
  }
}

for (const preference of ["app-off", "reduced"] as const) {
  test(`${preference}: immediate functional drawers without travel`, async ({ page }) => {
    if (preference === "reduced") await page.emulateMedia({ reducedMotion: "reduce" });
    else
      await page.evaluate(() => {
        document.documentElement.dataset.motion = "off";
      });
    for (const kind of ["navigation", "search", "annotations", "settings"] as const) {
      const entered = await motion(page, kind, 3);
      expect(entered.samples.every((sample) => sample.panel?.right === entered.width)).toBe(true);
      expect(entered.ends).toEqual([]);
      stableStage(entered);
      await page.keyboard.press("Escape");
      await expect(page.locator("[data-reader-side-layer]")).toHaveCount(0);
    }
  });
}

test("drawer width changes at the inclusive 560px breakpoint", async ({ page }) => {
  await page.setViewportSize({ width: 561, height: 500 });
  await page.evaluate(() => {
    document.documentElement.dataset.motion = "off";
    window.readerDrawer.show("settings");
  });
  const panel = page.getByRole("complementary", { name: "Reader settings" });
  const drawer = page.locator("[data-reader-drawer]");
  await expect(drawer).toHaveCSS("width", "430px");
  await expect(panel).toHaveCSS("width", "430px");
  await page.setViewportSize({ width: 560, height: 500 });
  await expect(drawer).toHaveCSS("width", "542px");
  await expect(panel).toHaveCSS("width", "542px");
});

test("interrupted entry, close/reopen and switches keep the latest drawer", async ({ page }) => {
  const partial = await holdEntry(page, "navigation", 0.4);
  expect(partial.left).toBeGreaterThan((await page.evaluate(() => innerWidth)) - partial.width);
  expect(partial.left).toBeLessThan(await page.evaluate(() => innerWidth));
  const closing = await motion(page, "close", 2);
  expect(closing.samples[0].inert).toBe(true);
  await motion(page, "settings", 3);
  await motion(page, "search", 3);
  await motion(page, "annotations");
  await expect(page.locator("[data-reader-drawer]")).toHaveCount(1);
  await expect(page.locator("[data-reader-panel]")).toHaveAttribute("aria-label", "Annotations");
  await expect(page.locator("[data-reader-side-layer]")).not.toHaveAttribute("inert");
  await motion(page, "close");
  await expect(page.locator("[data-reader-side-layer]")).toHaveCount(0);
});

test("closing content rejects focus and backdrop capture while the trigger regains focus", async ({
  page,
}) => {
  await page.evaluate(() => window.readerDrawer.show("search"));
  const drawer = page.locator("[data-reader-drawer]");
  await expect(drawer).toHaveAttribute("data-state", "open");
  await drawer.evaluate((element) => {
    window.readerDrawer.close();
    element.getAnimations()[0].pause();
  });
  const trigger = page.getByRole("button", { name: "Search", exact: true });
  await expect(trigger).toBeFocused();
  const result = await page.locator("[data-reader-side-layer]").evaluate((layer) => {
    layer.querySelector<HTMLInputElement>("input")!.focus();
    return {
      captured: layer.contains(document.activeElement),
      inert: layer.hasAttribute("inert"),
      pointerEvents: getComputedStyle(layer).pointerEvents,
      transient: layer.hasAttribute("data-application-transient"),
    };
  });
  expect(result).toEqual({ captured: false, inert: true, pointerEvents: "none", transient: false });
  await expect(trigger).toBeFocused();
  await drawer.evaluate((element) => element.getAnimations()[0].play());
  await expect(page.locator("[data-reader-side-layer]")).toHaveCount(0);
});

test("motion changes and cancellation retire exits without a transition event", async ({
  page,
}) => {
  const drawer = page.locator("[data-reader-drawer]");
  await page.evaluate(() => window.readerDrawer.show("settings"));
  await expect(drawer).toHaveAttribute("data-state", "open");
  const exitStarted = await page.evaluate(() => {
    window.readerDrawer.close();
    const layer = document.querySelector<HTMLElement>("[data-reader-side-layer]");
    document.documentElement.dataset.motion = "off";
    return layer?.inert;
  });
  expect(exitStarted).toBe(true);
  await expect(page.locator("[data-reader-side-layer]")).toHaveCount(0);
  await page.evaluate(() => {
    document.documentElement.dataset.motion = "on";
    window.readerDrawer.show("search");
  });
  await expect(drawer).toHaveAttribute("data-state", "open");
  const canceled = await drawer.evaluate((element) => {
    window.readerDrawer.close();
    const animations = element.getAnimations();
    animations.forEach((animation) => animation.cancel());
    return animations.length;
  });
  expect(canceled).toBe(1);
  await expect(page.locator("[data-reader-side-layer]")).toHaveCount(0);
});

test("actual teardown does not wait for drawer motion", async ({ page }) => {
  await motion(page, "settings", 3);
  await page.evaluate(() => window.readerDrawer.dispose());
  await expect(page.locator("[data-reader-side-layer]")).toHaveCount(0);
});

test("slowed drawer motion provides inspectable visual evidence", async ({ page }, testInfo) => {
  await holdEntry(page, "settings", 0.5, 0.1);
  await page.screenshot({ path: testInfo.outputPath("drawer-midpoint.png") });
  await page.evaluate(() =>
    document.querySelector("[data-reader-drawer]")!.getAnimations()[0].play(),
  );
  await expect(page.locator("[data-reader-drawer]")).toHaveAttribute("data-state", "open");
  await page.screenshot({ path: testInfo.outputPath("drawer-open.png") });
  await motion(page, "close");
});
