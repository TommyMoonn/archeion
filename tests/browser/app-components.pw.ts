import { expect, test } from "@playwright/test";
import { resolvedColor } from "./resolved-color";

async function libraryShellGeometry(page: import("@playwright/test").Page) {
  return page.evaluate(() => {
    const sidebar = document.querySelector<HTMLElement>(".sidebar")!;
    const main = document.querySelector<HTMLElement>(".page-shell")!;
    const titlebar = document.querySelector<HTMLElement>(".window-titlebar")!;
    const plane = titlebar.querySelector<HTMLElement>(".window-titlebar__navigation-plane");
    const sidebarStyle = getComputedStyle(sidebar);
    const mainStyle = getComputedStyle(main);
    const planeStyle = plane ? getComputedStyle(plane, "::after") : null;
    const sidebarRect = sidebar.getBoundingClientRect();
    const mainRect = main.getBoundingClientRect();
    return {
      sidebarRight: sidebarRect.right,
      sidebarBottom: sidebarRect.bottom,
      mainLeft: mainRect.left,
      mainTop: mainRect.top,
      mainRight: mainRect.right,
      mainBottom: mainRect.bottom,
      viewportBottom: window.innerHeight,
      titlebarRight: titlebar.getBoundingClientRect().right,
      planeRight: plane?.getBoundingClientRect().right,
      titlebarBackground: getComputedStyle(titlebar).backgroundColor,
      planeBackground: plane ? getComputedStyle(plane).backgroundColor : null,
      sidebarBackground: sidebarStyle.backgroundColor,
      mainBackground: mainStyle.backgroundColor,
      mainBorders: [
        mainStyle.borderTopWidth,
        mainStyle.borderRightWidth,
        mainStyle.borderBottomWidth,
        mainStyle.borderLeftWidth,
      ],
      mainRadius: mainStyle.borderRadius,
      mainOverflow: mainStyle.overflowY,
      sidebarRightBorder: sidebarStyle.borderRightWidth,
      sidebarBottomBorder: sidebarStyle.borderBottomWidth,
      sidebarBorderColor: sidebarStyle.borderInlineEndColor,
      sidebarBottomBorderColor: sidebarStyle.borderBottomColor,
      dividerWidth: planeStyle?.width,
      dividerColor: planeStyle?.backgroundColor,
    };
  });
}

for (const shellColors of ["equal", "distinct"]) {
  test(`Library aligns expanded and collapsed split planes with ${shellColors} shell colors`, async ({
    page,
  }, testInfo) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`/tests/browser/fixtures/?view=library&shellColors=${shellColors}`);
    for (const collapsed of [false, true]) {
      if (collapsed) await page.getByRole("button", { name: "Collapse sidebar" }).click();
      await expect(page.locator(".window-titlebar__navigation-plane")).toBeVisible();
      await expect
        .poll(async () => {
          const { planeRight, sidebarRight } = await libraryShellGeometry(page);
          return planeRight === sidebarRight;
        })
        .toBe(true);
      const geometry = await libraryShellGeometry(page);
      expect(geometry.planeRight).toBe(geometry.sidebarRight);
      expect(geometry.mainLeft).toBe(geometry.sidebarRight);
      expect(geometry.mainRight).toBe(geometry.titlebarRight);
      expect(geometry.mainBottom).toBe(geometry.viewportBottom);
      expect(geometry.titlebarBackground).toBe(geometry.mainBackground);
      expect(geometry.planeBackground).toBe(geometry.sidebarBackground);
      expect(geometry.sidebarBackground).toBe(
        shellColors === "equal" ? "rgb(32, 32, 32)" : "rgb(18, 60, 56)",
      );
      expect(geometry.mainBackground).toBe(
        shellColors === "equal" ? "rgb(32, 32, 32)" : "rgb(34, 40, 78)",
      );
      expect(geometry.mainBorders).toEqual(["0px", "0px", "0px", "0px"]);
      expect(geometry.mainRadius).toBe("0px");
      expect(geometry.mainOverflow).toBe("auto");
      expect(geometry.sidebarRightBorder).toBe("1px");
      expect(geometry.sidebarBottomBorder).toBe("0px");
      expect(geometry.dividerWidth).toBe("1px");
      expect(geometry.dividerColor).toBe(geometry.sidebarBorderColor);
      expect(geometry.dividerColor).toBe("rgb(85, 85, 85)");
      const dragHit = await page.evaluate(() => {
        const plane = document
          .querySelector(".library-titlebar-composition")!
          .getBoundingClientRect();
        return document
          .elementFromPoint(plane.right - 2, plane.top + plane.height / 2)
          ?.hasAttribute("data-tauri-drag-region");
      });
      expect(dragHit).toBe(true);
      const toggle = page.getByRole("button", {
        name: collapsed ? "Expand sidebar" : "Collapse sidebar",
      });
      expect(
        await toggle.evaluate((button) => button.closest("[data-tauri-drag-region]")),
      ).toBeNull();
      await toggle.focus();
      await expect(toggle).toBeFocused();
      await page.screenshot({
        path: testInfo.outputPath(`${shellColors}-${collapsed ? "collapsed" : "expanded"}.png`),
      });
    }
  });

  test(`Library stacks flat planes with a horizontal divider for ${shellColors} shell colors`, async ({
    page,
  }, testInfo) => {
    await page.setViewportSize({ width: 480, height: 800 });
    await page.goto(`/tests/browser/fixtures/?view=library&shellColors=${shellColors}`);
    const geometry = await libraryShellGeometry(page);
    expect(geometry.mainTop).toBe(geometry.sidebarBottom);
    expect(geometry.mainBottom).toBe(geometry.viewportBottom);
    expect(geometry.mainLeft).toBe(0);
    expect(geometry.sidebarRightBorder).toBe("0px");
    expect(geometry.sidebarBottomBorder).toBe("1px");
    expect(geometry.sidebarBottomBorderColor).toBe("rgb(85, 85, 85)");
    expect(geometry.mainBorders).toEqual(["0px", "0px", "0px", "0px"]);
    expect(geometry.mainRadius).toBe("0px");
    expect(geometry.titlebarBackground).toBe(
      shellColors === "equal" ? "rgb(32, 32, 32)" : "rgb(72, 24, 48)",
    );
    await expect(page.locator('[data-window-titlebar-presentation="split"]')).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Collapse sidebar" })).toHaveCount(0);
    await page.screenshot({ path: testInfo.outputPath(`${shellColors}-stacked.png`) });
  });
}

for (const deviceScaleFactor of [1, 1.25, 1.5]) {
  test(`Library titlebar shares sidebar width and collapsed icon centers at DPR ${deviceScaleFactor}`, async ({
    browser,
    baseURL,
  }, testInfo) => {
    const context = await browser.newContext({
      baseURL,
      deviceScaleFactor,
      viewport: { width: 1280, height: 800 },
    });
    const page = await context.newPage();
    try {
      await page.goto("/tests/browser/fixtures/?view=library&shellColors=distinct");
      for (const width of [1280, 700]) {
        await page.setViewportSize({ width, height: 800 });
        for (const collapsed of [false, true]) {
          const toggle = page.getByRole("button", {
            name: collapsed ? "Expand sidebar" : "Collapse sidebar",
          });
          await expect(toggle).toBeVisible();
          const geometry = await page.evaluate(() => {
            const toggle = document
              .querySelector(".library-titlebar-composition button")!
              .getBoundingClientRect();
            const navigation = document
              .querySelector(".sidebar__nav .nav-item > svg")!
              .getBoundingClientRect();
            const titlebar = document.querySelector(".window-titlebar")!.getBoundingClientRect();
            const composition = document
              .querySelector(".library-titlebar-composition")!
              .getBoundingClientRect();
            const sidebar = document.querySelector(".sidebar")!.getBoundingClientRect();
            const wordmark = document
              .querySelector(".library-titlebar-composition__wordmark")
              ?.getBoundingClientRect();
            return {
              toggleRight: toggle.right,
              compositionRight: composition.right,
              sidebarRight: sidebar.right,
              toggleCenter: toggle.left + toggle.width / 2,
              navigationCenter: navigation.left + navigation.width / 2,
              titlebarHeight: titlebar.height,
              toggleOffset: toggle.top + toggle.height / 2 - (titlebar.top + titlebar.height / 2),
              wordmarkOffset: wordmark
                ? wordmark.top + wordmark.height / 2 - (titlebar.top + titlebar.height / 2)
                : null,
            };
          });
          expect(geometry.compositionRight).toBeCloseTo(geometry.sidebarRight, 4);
          expect(geometry.compositionRight - geometry.toggleRight).toBeCloseTo(12.5, 4);
          if (collapsed) {
            expect(geometry.toggleCenter).toBeCloseTo(geometry.navigationCenter, 4);
          }
          expect(geometry.titlebarHeight).toBe(38);
          expect(geometry.toggleOffset).toBeCloseTo(2, 4);
          // Font line boxes are quantized to subpixels, unlike the integer control box.
          if (!collapsed) expect(geometry.wordmarkOffset).toBeCloseTo(2, 1);
          await expect(page.getByRole("button", { name: "Open Quick Actions" })).toHaveCount(0);
          await expect(
            page.getByRole("button", { name: "Reveal active archive folder" }),
          ).toHaveCount(0);
          await page.screenshot({
            path: testInfo.outputPath(`${width}-${collapsed ? "collapsed" : "expanded"}.png`),
          });
          await toggle.click();
        }
      }
    } finally {
      await context.close();
    }
  });
}

test("responsive titlebar removal focuses current navigation and archive utilities close back to their trigger", async ({
  page,
}) => {
  await page.goto("/tests/browser/fixtures/?view=library");
  const navigation = page.getByRole("navigation", { name: "Library navigation" });
  await navigation.getByRole("button", { name: "Series" }).click();
  await page.getByRole("button", { name: "Collapse sidebar" }).focus();
  await page.setViewportSize({ width: 480, height: 800 });
  await expect(navigation.getByRole("button", { name: "Series" })).toBeFocused();
  await page.setViewportSize({ width: 1280, height: 800 });
  const trigger = page.getByRole("button", { name: "Current archive:", exact: false });
  await trigger.click();
  const menu = page.getByRole("menu", { name: "Archives" });
  await expect(menu.getByRole("menuitem", { name: "Fixture archive" })).toHaveAttribute(
    "aria-current",
    "true",
  );
  await expect(menu).toHaveCSS("min-width", "168px");
  await expect(menu).toHaveCSS("max-width", "420px");
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(trigger).toBeFocused();
  for (const label of ["Reveal archive folder", "Manage archives"]) {
    await trigger.click();
    const action = page.getByRole("menuitem", { name: label, exact: true });
    await action.focus();
    await action.press("Enter");
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(trigger).toBeFocused();
  }
});

test("Library split presentation leaves Reader on frame chrome and returns without stale content", async ({
  page,
}) => {
  await page.goto("/tests/browser/fixtures/?view=library&shellColors=distinct");
  await expect(page.locator(".window-titlebar")).toHaveCSS("background-color", "rgb(34, 40, 78)");
  await page.getByRole("button", { name: "Enter Reader" }).click();
  await expect(page.locator('[data-window-titlebar-presentation="split"]')).toHaveCount(0);
  await expect(page.locator(".library-titlebar-composition")).toHaveCount(0);
  await expect(page.locator(".window-titlebar")).toHaveCSS("background-color", "rgb(72, 24, 48)");
  await page.getByRole("button", { name: "Return to Library" }).click();
  await expect(page.locator('[data-window-titlebar-presentation="split"]')).toHaveCount(1);
  await expect(page.locator(".window-titlebar")).toHaveCSS("background-color", "rgb(34, 40, 78)");
});

test("forced colors preserve vertical and stacked Library dividers without enclosing the workspace", async ({
  page,
}) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/tests/browser/fixtures/?view=library&shellColors=equal");
  for (const width of [1280, 480]) {
    await page.setViewportSize({ width, height: 800 });
    await expect(page.locator('[data-window-titlebar-presentation="split"]')).toHaveCount(
      width > 560 ? 1 : 0,
    );
    const geometry = await libraryShellGeometry(page);
    expect(geometry.mainBorders).toEqual(["0px", "0px", "0px", "0px"]);
    expect(geometry.mainRadius).toBe("0px");
    expect(geometry.sidebarRightBorder).toBe(width > 560 ? "1px" : "0px");
    expect(geometry.sidebarBottomBorder).toBe(width > 560 ? "0px" : "1px");
    expect(geometry.sidebarBorderColor).not.toBe("rgba(0, 0, 0, 0)");
    expect(geometry.sidebarBorderColor).not.toBe("rgb(85, 85, 85)");
    if (width <= 560) expect(geometry.sidebarBottomBorderColor).toBe(geometry.sidebarBorderColor);
    if (width > 560) expect(geometry.dividerColor).toBe(geometry.sidebarBorderColor);
  }
});

test("Reader continuation stays centered and its action fits a short, narrow window", async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/tests/browser/fixtures/?view=reader-next-volume");
  const prompt = page.getByRole("complementary", { name: "Next volume" });
  const open = prompt.getByRole("button", { name: "Open next volume" });
  const title = prompt.getByText(/^The Second Volume/);
  await expect(open).toBeVisible();
  await expect(prompt).toHaveCSS("width", "520px");
  await expect(prompt).toHaveCSS("bottom", "18px");
  await expect(prompt).not.toHaveCSS("box-shadow", "none");
  await expect(title).toHaveCSS("text-overflow", "ellipsis");
  await expect.poll(() => title.evaluate((node) => node.scrollWidth > node.clientWidth)).toBe(true);
  await expect.poll(async () => (await prompt.boundingBox())?.x).toBe(380);
  await prompt.screenshot({ path: testInfo.outputPath("next-volume-wide.png") });

  await page.setViewportSize({ width: 560, height: 640 });
  await expect(prompt).toHaveCSS("bottom", "10px");
  await expect(prompt).toHaveCSS("flex-direction", "column");
  await expect.poll(async () => (await prompt.boundingBox())?.x).toBe(20);
  await expect.poll(async () => (await open.boundingBox())?.width).toBe(489);
  await page.keyboard.press("Tab");
  await expect(open).toBeFocused();
  await expect(open).toHaveCSS("outline-width", "2px");
  await prompt.screenshot({ path: testInfo.outputPath("next-volume-narrow.png") });

  await page.emulateMedia({ forcedColors: "active", colorScheme: "light" });
  await expect(prompt).toHaveCSS("border-top-color", await resolvedColor(prompt, "CanvasText"));
  await expect(prompt).toHaveCSS("box-shadow", "none");
  await expect(open).toHaveCSS("outline-width", "2px");
});

test("Reader progress exposes the committed value after keyboard seeking", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/?view=reader", { waitUntil: "domcontentloaded" });

  const progress = page.getByRole("slider", { name: "Reading progress" });
  await expect(progress).toHaveAttribute("aria-valuenow", "32");
  await progress.focus();
  await progress.press("ArrowRight");
  await expect(progress).toHaveAttribute("aria-valuenow", "33");
  await expect(progress).toHaveAttribute("aria-valuetext", "33% · Chapter One");
  await page.getByRole("button", { name: "After progress" }).focus();
  await expect(progress).toHaveAttribute("aria-valuenow", "33");
  await expect(progress).toHaveAttribute("aria-valuetext", "33% · Chapter One");
});

test("Reader hover and drag preview preserve committed semantics until seek commits", async ({
  page,
}) => {
  await page.goto("/tests/browser/fixtures/?view=reader", { waitUntil: "domcontentloaded" });

  const progress = page.getByRole("slider", { name: "Reading progress" });
  const fill = progress.locator("[data-reader-progress-fill]");
  const preview = progress.locator("[data-reader-progress-preview]");
  await expect(progress).toBeVisible();
  const bounds = await progress.boundingBox();
  expect(bounds).not.toBeNull();
  const y = bounds!.y + 5;
  const fillFraction = async () =>
    (await fill.evaluate((element) => element.getBoundingClientRect().width)) / bounds!.width;
  await page.mouse.move(bounds!.x + bounds!.width * 0.75, y);

  await expect(preview).toContainText("75%");
  await expect(progress).toHaveAttribute("aria-valuenow", "32");
  await expect(progress).toHaveAttribute("aria-valuetext", "32% · Chapter One");
  await expect.poll(() => fillFraction()).toBeCloseTo(0.32, 2);

  await page.mouse.down();
  await page.mouse.move(bounds!.x + bounds!.width * 0.6, y);
  await expect(preview).toContainText("60%");
  await expect(progress).toHaveAttribute("aria-valuenow", "32");
  await expect(progress).toHaveAttribute("aria-valuetext", "32% · Chapter One");
  await expect.poll(() => fillFraction()).toBeCloseTo(0.32, 2);

  await page.mouse.up();
  await expect(progress).toHaveAttribute("aria-valuenow", "60");
  await expect(progress).toHaveAttribute("aria-valuetext", "60% · Chapter One");
  await expect.poll(() => fillFraction()).toBeCloseTo(0.6, 2);

  await page.mouse.move(0, 0);
  await page.getByRole("button", { name: "After progress" }).focus();
  await expect(preview).toHaveCount(0);
  await expect(progress).toHaveAttribute("aria-valuenow", "60");
});

for (const placement of ["top", "side"] as const) {
  test(`Reader ${placement} progress preview clamps independently of the handle and retains focus colors`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 400, height: 340 });
    await page.emulateMedia({ reducedMotion: "reduce", colorScheme: "light" });
    await page.goto(`/tests/browser/fixtures/?view=reader&placement=${placement}`);
    const slider = page.getByRole("slider", { name: "Reading progress" });
    const track = slider.locator("[data-reader-progress-track]");
    const fill = slider.locator("[data-reader-progress-fill]");
    const handle = slider.locator("[data-reader-progress-handle]");
    const preview = slider.locator("[data-reader-progress-preview]");
    const vertical = placement === "side";
    await expect(slider).toHaveAttribute("aria-orientation", vertical ? "vertical" : "horizontal");
    await expect(track).toHaveCSS(vertical ? "width" : "height", vertical ? "3px" : "2px");
    await expect(track).toHaveCSS(
      "background-color",
      await resolvedColor(slider, "var(--reader-surface)"),
    );
    await page.keyboard.press("Tab");
    await slider.focus();
    await expect(slider).toBeFocused();
    await expect(preview.getByText("32%")).toHaveCSS("font-variant-numeric", "tabular-nums");
    await slider.press("End");
    await expect(slider).toHaveAttribute("aria-valuenow", "100");
    await expect(preview).toHaveText("100%Chapter One");

    const handleSize = await slider.evaluate(
      (node) => 0.6 * parseFloat(getComputedStyle(node.ownerDocument.documentElement).fontSize),
    );
    await expect(handle).toHaveCSS("border-top-width", "2px");
    await expect(handle).toHaveCSS(
      "border-top-color",
      await resolvedColor(slider, "var(--reader-bg)"),
    );
    await expect(handle).toHaveCSS("box-shadow", "none");
    const axis = vertical ? "y" : "x";
    const size = vertical ? "height" : "width";
    const bounds = (await slider.boundingBox())!;
    const handleBounds = (await handle.boundingBox())!;
    expect(handleBounds.width).toBeCloseTo(handleSize, 1);
    expect(handleBounds.height).toBeCloseTo(handleSize, 1);
    const previewBounds = (await preview.boundingBox())!;
    const trackEnd = bounds[axis] + bounds[size];
    expect(handleBounds[axis] + handleBounds[size] / 2).toBeCloseTo(trackEnd, 1);
    expect(previewBounds[axis] + previewBounds[size]).toBeCloseTo(trackEnd - 8, 0);

    if (vertical) {
      await slider.press("ArrowUp");
      await expect(slider).toHaveAttribute("aria-valuenow", "99");
      await slider.press("ArrowDown");
      await expect(slider).toHaveAttribute("aria-valuenow", "100");
    }

    const outline = () =>
      slider.evaluate((node) => {
        const focus = getComputedStyle(node, "::before");
        return { color: focus.outlineColor, style: focus.outlineStyle, width: focus.outlineWidth };
      });
    await expect.poll(outline).toEqual({
      color: await resolvedColor(slider, "var(--reader-focus)"),
      style: "solid",
      width: "2px",
    });

    await page.emulateMedia({ forcedColors: "active" });
    const systemColors = {
      canvas: await resolvedColor(slider, "Canvas"),
      text: await resolvedColor(slider, "CanvasText"),
      highlight: await resolvedColor(slider, "Highlight"),
    };
    await expect(track).toHaveCSS("background-color", systemColors.canvas);
    await expect(fill).toHaveCSS("background-color", systemColors.highlight);
    await expect(handle).toHaveCSS("background-color", systemColors.highlight);
    await expect(handle).toHaveCSS("border-top-color", systemColors.canvas);
    await expect(preview).toHaveCSS("background-color", systemColors.canvas);
    await expect(preview).toHaveCSS("border-top-color", systemColors.text);
    await expect(preview).toHaveCSS("box-shadow", "none");
    await expect(preview.getByText("100%")).toHaveCSS("color", systemColors.text);
    await expect(preview.getByText("Chapter One")).toHaveCSS("color", systemColors.text);
    await expect.poll(outline).toEqual({
      color: systemColors.highlight,
      style: "solid",
      width: "2px",
    });
  });
}

test("narrow Library navigation keeps names and positions its collapsed tooltip", async ({
  page,
}) => {
  await page.setViewportSize({ width: 700, height: 800 });
  await page.goto("/tests/browser/fixtures/?view=library", { waitUntil: "domcontentloaded" });

  const navigation = page.getByRole("navigation", { name: "Library navigation" });
  await page.getByRole("button", { name: "Collapse sidebar" }).click();
  const series = navigation.getByRole("button", { name: "Series" });
  await expect(series.locator("span")).toBeHidden();
  await series.hover();

  const tooltip = page.locator(".app-tooltip");
  await expect(tooltip).toHaveText("Series");
  const bounds = await tooltip.boundingBox();
  expect(bounds).not.toBeNull();
  expect(bounds!.x).toBeGreaterThanOrEqual(0);
  expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(700);

  await page.setViewportSize({ width: 480, height: 800 });
  await expect(series).toBeVisible();
  await expect(series.locator("span")).toBeVisible();
  await expect(navigation.getByRole("button", { name: "Library" })).toBeVisible();

  await page.setViewportSize({ width: 700, height: 800 });
  await expect(series.locator("span")).toBeHidden();
  await page.keyboard.press("Tab");
  await series.focus();
  await expect(tooltip).toHaveText("Series");
});

test("Dialog moves focus inside and returns it to its opener on Escape", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/?view=dialog", { waitUntil: "domcontentloaded" });

  const opener = page.getByRole("button", { name: "Open sample dialog" });
  await opener.click();
  const dialog = page.getByRole("dialog", { name: "Sample dialog" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();

  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(opener).toBeFocused();
});

test("Library workspace preserves responsive and compact page insets", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/?view=library&shellColors=distinct");
  const main = page.locator(".page-shell");
  for (const { width, height, comfortable, compact } of [
    { width: 1280, height: 800, comfortable: "42px 32px 36px", compact: "30px 32px 28px" },
    { width: 820, height: 640, comfortable: "28px 24px 26px", compact: "30px 24px 28px" },
    { width: 560, height: 640, comfortable: "34px 18px 28px", compact: "30px 18px 28px" },
  ]) {
    await page.setViewportSize({ width, height });
    for (const [density, padding] of [
      ["comfortable", comfortable],
      ["compact", compact],
    ]) {
      await page.evaluate((density) => {
        document.documentElement.dataset.density = density;
      }, density);
      await expect(main).toHaveCSS("padding", padding);
    }
  }
});
