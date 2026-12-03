import { expect, test, type Locator, type Page } from "@playwright/test";
import { resolvedColor } from "./resolved-color";

async function openSurface(page: Page) {
  await page.goto("/tests/browser/fixtures/reader-interactions.html");
  await expect.poll(() => page.evaluate(() => window.readerInteractions?.ready())).toBe(true);
}
for (const forcedColors of ["none", "active"] as const) {
  test(`page-turn edges follow the viewport and show inset keyboard focus in ${forcedColors} colors`, async ({
    page,
  }) => {
    await page.emulateMedia({ forcedColors, reducedMotion: "reduce" });
    await openSurface(page);
    await page.evaluate(async () => {
      const root = document.querySelector<HTMLElement>("#root")!;
      root.classList.add("reader-page");
      root.dataset.readerTheme = "sepia";
      Object.assign(root.style, { width: "560px", height: "420px" });
      document.documentElement.style.fontSize = "150%";
      await window.readerInteractions.open("nested-prose", "paged");
    });
    await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
    const stage = page.locator(".epub-viewer__stage");
    const previous = page.getByRole("button", { name: "Previous page" });
    const next = page.getByRole("button", { name: "Next page" });
    const viewport = await stage.boundingBox();
    expect(viewport).toMatchObject({ width: 560, height: 420 });
    if (!viewport) throw new Error("Reader stage is unavailable");
    const movePointerOffEdges = () =>
      page.mouse.move(viewport.x + viewport.width / 2, viewport.y + viewport.height / 2);
    await movePointerOffEdges();
    const systemColors = await page.evaluate(() => {
      const sample = document.body.appendChild(document.createElement("span"));
      sample.style.color = "Highlight";
      const highlight = getComputedStyle(sample).color;
      sample.style.color = "ButtonText";
      const buttonText = getComputedStyle(sample).color;
      sample.remove();
      return { highlight, buttonText };
    });
    const readerColors = await stage.evaluate((element) => {
      const sample = element.appendChild(document.createElement("span"));
      sample.style.color = "var(--reader-focus)";
      const focus = getComputedStyle(sample).color;
      sample.style.color = "var(--reader-bg)";
      const background = getComputedStyle(sample).color;
      sample.remove();
      return { focus, background };
    });

    for (const [zone, x, shadowOffset] of [
      [previous, viewport.x, "7px"],
      [next, viewport.x + viewport.width - 48, "-7px"],
    ] as const) {
      await expect(zone).toHaveAttribute("tabindex", "-1");
      await expect.poll(() => zone.boundingBox()).toEqual({ ...viewport, x, width: 48 });
      const icon = zone.locator(':scope > [aria-hidden="true"]');
      await expect(icon).toHaveCSS("opacity", "0");
      await zone.hover();
      await expect(icon).toHaveCSS("opacity", "0.65");
      if (forcedColors === "active") {
        await expect(icon).toHaveCSS("color", systemColors.buttonText);
      }
      await expect(zone).toHaveCSS("outline-style", "none");

      await movePointerOffEdges();
      await page.evaluate(() => {
        document.documentElement.dataset.focusPresentation = "keyboard-navigation";
      });
      await zone.focus();
      await expect(zone).toBeFocused();
      await expect(zone).toHaveCSS(
        "outline-color",
        forcedColors === "active" ? systemColors.highlight : readerColors.focus,
      );
      await expect(zone).toHaveCSS("outline-style", "solid");
      await expect(zone).toHaveCSS("outline-width", "2px");
      await expect(zone).toHaveCSS("outline-offset", "-2px");
      await expect(icon).toHaveCSS("opacity", "0.65");
      if (forcedColors === "active") {
        await expect(zone).toHaveCSS("box-shadow", "none");
      } else {
        await expect(zone).toHaveCSS(
          "box-shadow",
          `${readerColors.background} 0px 0px 0px 4px inset, ${readerColors.focus} ${shadowOffset} 0px 0px 0px inset`,
        );
      }
      await expect.poll(() => zone.boundingBox()).toEqual({ ...viewport, x, width: 48 });
      await zone.blur();
    }

    await page.evaluate(() => window.readerInteractions.open("nested-prose", "continuous"));
    await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
    await expect(previous).toHaveCount(0);
    await expect(next).toHaveCount(0);
    for (const host of [page.locator(".epub-viewer"), stage, stage.locator(".epub-container")]) {
      await expect(host).toHaveCSS("overscroll-behavior-x", "none");
      await expect(host).toHaveCSS("overscroll-behavior-y", "contain");
    }
  });
}

async function chapter(page: Page, title: string) {
  for (const frame of page.frames()) if ((await frame.title()) === title) return frame;
  throw new Error(`Synthetic chapter not mounted: ${title}`);
}
async function navigate(page: Page, section: string) {
  expect(
    await page.evaluate((target) => window.readerInteractions.navigate(target), section),
    section,
  ).toBe(true);
  await expect
    .poll(() => page.evaluate(() => window.readerInteractions.metrics().retiredListeners))
    .toBe(0);
}
async function selectPassage(page: Page, title: string, id: string) {
  const frame = await chapter(page, title);
  await selectContents(frame.locator(`#${id}`));
  await expect(page.getByRole("menu", { name: "Highlight color" })).toBeVisible();
  return frame;
}

async function selectContents(passage: Locator) {
  await passage.evaluate((element) => {
    const range = element.ownerDocument.createRange();
    range.selectNodeContents(element);
    const selection = element.ownerDocument.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
  });
}

async function settlePassage(page: Page) {
  let previous = "";
  let stable = 0;
  await expect
    .poll(
      async () => {
        const signature = await page.evaluate(() => {
          const scroller = document.querySelector<HTMLElement>(".epub-container")!;
          return JSON.stringify([
            scroller.scrollTop,
            scroller.scrollHeight,
            [...document.querySelectorAll(".archeion-highlight rect")].map((element) =>
              element.getBoundingClientRect().toJSON(),
            ),
          ]);
        });
        stable = signature === previous ? stable + 1 : 0;
        previous = signature;
        return stable;
      },
      { intervals: [100] },
    )
    .toBeGreaterThanOrEqual(4);
}

test.beforeEach(async ({ page }) => {
  await page.route("**/*", (route) =>
    new URL(route.request().url()).hostname === "127.0.0.1" ? route.continue() : route.abort(),
  );
});

test("footnote links keep keyboard focus and the overlay follows an offscreen EPUB anchor", async ({
  page,
}) => {
  await page.setViewportSize({ width: 520, height: 650 });
  await openSurface(page);
  await page.locator("#root").evaluate((host) => {
    host.style.width = "100vw";
    host.style.height = "100dvh";
  });
  await page.evaluate(() => window.readerInteractions.open("nested-prose", "paged"));
  await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
  const frame = await chapter(page, "nested");
  await frame.locator("#note-1 p").evaluate((paragraph) => {
    const link = paragraph.ownerDocument.createElement("a");
    link.href = "#nested-anchor";
    const emphasis = paragraph.ownerDocument.createElement("em");
    emphasis.textContent = "Survey text";
    link.append(emphasis);
    paragraph.append(" ", link);
  });
  const anchor = frame.getByRole("link", { name: "Read the field note" });
  await anchor.press("Enter");
  const note = page.getByRole("dialog", { name: "Footnote", exact: true });
  const close = note.getByRole("button", { name: "Close footnote" });
  const back = note.getByRole("button", { name: "Return", exact: true });
  const text = note.getByRole("button", { name: "Survey text", exact: true });
  await expect(close).toBeFocused();
  await expect(note).toHaveCSS("width", "500px");
  await page.keyboard.press("Tab");
  await expect(back).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(text).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(close).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(text).toBeFocused();

  await anchor.evaluate((element) => {
    element.style.position = "relative";
    element.style.left = "-2000px";
  });
  await page.evaluate(() => window.dispatchEvent(new Event("resize")));
  await expect.poll(async () => (await note.boundingBox())?.x).toBe(12);
  await expect(note).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("Escape");
  await expect(note).toHaveCount(0);
  await expect(anchor).toBeFocused();
});

test("the footnote close glyph uses the system button color on hover", async ({ page }) => {
  await page.emulateMedia({ forcedColors: "active" });
  await openSurface(page);
  await page.evaluate(() => window.readerInteractions.open("nested-prose", "paged"));
  await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
  const frame = await chapter(page, "nested");
  await frame.getByRole("link", { name: "Read the field note" }).click();
  const close = page.getByRole("button", { name: "Close footnote", exact: true });
  await expect(close).toBeFocused();
  const buttonText = await page.evaluate(() => {
    const probe = document.body.appendChild(document.createElement("span"));
    probe.style.cssText = "forced-color-adjust: none; color: ButtonText";
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  });
  await close.hover();
  await expect(close).toHaveCSS("color", buttonText);
  await expect(close.locator("svg")).toHaveCSS("color", buttonText);
});

test("external destinations wrap and dismissal returns focus to the EPUB link", async ({
  page,
}) => {
  await page.setViewportSize({ width: 420, height: 600 });
  await openSurface(page);
  await page.locator("#root").evaluate((host) => {
    host.style.width = "100vw";
    host.style.height = "100dvh";
  });
  await page.evaluate(() => window.readerInteractions.open("nested-prose", "paged"));
  await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
  const frame = await chapter(page, "nested");
  const url = `https://example.com/${"longunbrokenpath".repeat(18)}`;
  const link = frame.getByRole("link", { name: "Read the field note" });
  await link.evaluate((anchor, href) => {
    anchor.removeAttribute("epub:type");
    anchor.removeAttributeNS("http://www.idpf.org/2007/ops", "type");
    anchor.setAttribute("href", href);
  }, url);
  await link.press("Enter");

  const dialog = page.getByRole("dialog", { name: "Open external link?" });
  const cancel = dialog.getByRole("button", { name: "Cancel" });
  await expect(cancel).toBeFocused();
  await expect(dialog).toBeInViewport({ ratio: 1 });
  const destination = dialog.getByText(url, { exact: true });
  await expect(destination).toBeVisible();
  expect(await destination.evaluate((element) => element.scrollWidth)).toBe(
    await destination.evaluate((element) => element.clientWidth),
  );
  await page.keyboard.press("Tab");
  await expect(dialog.getByRole("button", { name: "Open in browser" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator("[data-reader-external-link]")).toHaveCount(0);
  await expect(link).toBeFocused();

  await page.emulateMedia({ forcedColors: "active" });
  await link.evaluate((anchor) => anchor.setAttribute("href", "javascript:void(0)"));
  await link.press("Enter");
  const feedback = page.getByRole("status").filter({ hasText: "This EPUB link cannot be opened" });
  await expect(feedback).toBeInViewport({ ratio: 1 });
  const { canvas, canvasText } = await page.evaluate(() => {
    const probe = document.body.appendChild(document.createElement("span"));
    probe.style.cssText = "forced-color-adjust: none; color: CanvasText; background: Canvas";
    const { backgroundColor: canvas, color: canvasText } = getComputedStyle(probe);
    probe.remove();
    return { canvas, canvasText };
  });
  await expect(feedback).toHaveCSS("background-color", canvas);
  await expect(feedback).toHaveCSS("color", canvasText);
  await expect(feedback).toHaveCSS("border-top-color", canvasText);
  await expect(feedback.getByText("This EPUB link cannot be opened safely.")).toBeInViewport({
    ratio: 1,
  });
  await feedback.getByRole("button", { name: "Dismiss link message" }).click();
  await expect(feedback).toHaveCount(0);
});

test("annotations, bookmark CFIs, search emphasis and event hooks survive 42 section transitions and remounts", async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  await openSurface(page);
  const highlight = await page.evaluate(() =>
    window.readerInteractions.saveHighlight("section-01-p1"),
  );
  const bookmark = await page.evaluate(() =>
    window.readerInteractions.bookmark("section-01-anchor"),
  );
  await expect(page.locator(".archeion-highlight")).toHaveCount(1);
  await page.evaluate(() => window.readerInteractions.search("Fixture section-01, passage 1."));
  await expect
    .poll(() => page.evaluate(() => window.readerInteractions.searchState().status))
    .toBe("ready");
  const result = await page.evaluate(() => window.readerInteractions.searchState().results[0]);
  expect(result).toBeDefined();
  expect(await page.evaluate((id) => window.readerInteractions.followSearch(id), result.id)).toBe(
    true,
  );
  await expect(page.locator(".archeion-search-match-emphasis")).toHaveCount(1);
  const oldDocument = await page.evaluateHandle(
    () =>
      [...document.querySelectorAll<HTMLIFrameElement>(".epub-viewer iframe")].find(
        (frame) => frame.contentDocument?.title === "section-01",
      )!.contentDocument!,
  );
  const samples = [];
  for (let index = 2; index <= 42; index++) {
    await navigate(page, `section-${String(index).padStart(2, "0")}`);
    let metrics = await page.evaluate(() => window.readerInteractions.metrics());
    await expect
      .poll(async () => {
        metrics = await page.evaluate(() => window.readerInteractions.metrics());
        return metrics.livingDocuments === metrics.mountedFrames && metrics.retiredListeners === 0;
      })
      .toBe(true);
    // Six interaction callbacks, including native context menus, plus media readiness.
    expect(metrics.listeners).toBe(metrics.livingDocuments * 7);
    expect(metrics.livingDocuments).toBe(metrics.mountedFrames);
    samples.push(metrics);
  }
  expect(
    await oldDocument.evaluate((doc) => Boolean(doc.defaultView?.frameElement?.isConnected)),
  ).toBe(false);
  const keysBefore = await page.evaluate(() => window.readerInteractions.keys());
  await oldDocument.evaluate((doc) =>
    doc.dispatchEvent(new KeyboardEvent("keydown", { key: "F8", bubbles: true })),
  );
  expect(await page.evaluate(() => window.readerInteractions.keys())).toBe(keysBefore);
  for (let repeat = 0; repeat < 3; repeat++) {
    expect(
      await page.evaluate((saved) => window.readerInteractions.followBookmark(saved), bookmark),
    ).toBe(true);
    const remounted = await chapter(page, "section-01");
    expect(
      await remounted.locator("#section-01-p1").evaluate((element) => element.textContent),
    ).toBe(highlight.selectedText);
    expect(await page.evaluate(() => window.readerInteractions.cfi("section-01-p1"))).toBe(
      highlight.cfiRange,
    );
    expect(await page.evaluate(() => window.readerInteractions.cfi("section-01-anchor"))).toBe(
      bookmark.cfiRange,
    );
    await expect(page.locator(".archeion-highlight")).toHaveCount(1);
    await expect(page.locator(".archeion-search-match-emphasis")).toHaveCount(1);
    await page.evaluate((target) => window.readerInteractions.navigate(target), highlight.cfiRange);
    await settlePassage(page);
    // Click a painted highlight fragment beyond the shorter search underline.
    // epub.js proxies real iframe input to its pointer-transparent SVG marks.
    const painted = await page.locator(".archeion-highlight rect").last().boundingBox();
    expect(painted).not.toBeNull();
    await page.mouse.click(painted!.x + painted!.width / 2, painted!.y + painted!.height / 2);
    await expect(page.getByRole("menuitem", { name: "Edit note", exact: true })).toBeVisible();
    await page.getByRole("menuitem", { name: "Edit note", exact: true }).click();
    expect(await page.evaluate(() => window.readerInteractions.note())).toBe(highlight.id);
    await remounted.locator("body").evaluate((body) => {
      body.tabIndex = -1;
      body.focus();
    });
    await page.keyboard.press("F8");
    expect(await page.evaluate(() => window.readerInteractions.keys())).toBe(
      keysBefore + repeat + 1,
    );
    await navigate(page, "section-42");
  }
  expect(
    await page.evaluate((saved) => window.readerInteractions.followBookmark(saved), bookmark),
  ).toBe(true);
  await settlePassage(page);
  await selectPassage(page, "section-01", "section-01-p1");
  await page.evaluate(() => window.readerInteractions.holdDictionary());
  await page.getByRole("menuitem", { name: "Define", exact: true }).click();
  await expect(
    page
      .getByRole("dialog")
      .filter({ has: page.getByRole("button", { name: "Close definition" }) }),
  ).toBeVisible();
  await navigate(page, "section-42");
  await page.evaluate(() => window.readerInteractions.finishDictionary());
  await expect(
    page
      .getByRole("dialog")
      .filter({ has: page.getByRole("button", { name: "Close definition" }) }),
  ).toHaveCount(0);
  await navigate(page, "section-01");
  const noteTarget = await page.evaluate(() => window.readerInteractions.cfi("long-note-link"));
  await navigate(page, noteTarget);
  await settlePassage(page);
  await (await chapter(page, "section-01")).locator("#long-note-link").click();
  await expect(page.getByRole("dialog", { name: "Footnote", exact: true })).toBeVisible();
  await expect(page.getByRole("dialog", { name: "Footnote", exact: true })).toContainText(
    "Original long-spine survey note.",
  );
  await navigate(page, "section-21");
  await expect(page.getByRole("dialog", { name: "Footnote", exact: true })).toHaveCount(0);
  const illustration = (await chapter(page, "section-21")).locator("#long-media");
  await illustration.scrollIntoViewIfNeeded();
  await settlePassage(page);
  await illustration.focus();
  await illustration.press("Enter");
  await expect(page.getByRole("dialog", { name: "Illustration", exact: true })).toBeVisible();
  await navigate(page, "section-42");
  await expect(page.locator("[data-reader-illustration]")).toHaveCount(0);
  expect(await page.evaluate(() => window.readerInteractions.errors())).toEqual([]);
  await page.evaluate(() => window.readerInteractions.dispose());
  await expect(page.locator(".epub-viewer iframe")).toHaveCount(0);
  expect((await page.evaluate(() => window.readerInteractions.metrics())).listeners).toBe(0);
  await testInfo.attach("listener-remount-evidence", {
    body: JSON.stringify({ highlight, bookmark, result, samples }),
    contentType: "application/json",
  });
});

test("selection palette accepts keyboard color navigation and launches the note action", async ({
  page,
}) => {
  await openSurface(page);
  await selectPassage(page, "section-01", "section-01-p1");
  const palette = page.getByRole("menu", { name: "Highlight color" });
  const yellow = palette.getByRole("menuitemradio", { name: "yellow highlight" });
  const green = palette.getByRole("menuitemradio", { name: "green highlight" });
  const note = palette.getByRole("menuitem", { name: "Highlight and add note" });
  await yellow.press("ArrowRight");
  await expect(green).toBeFocused();
  await page.keyboard.press("End");
  await expect(note).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => window.readerInteractions.note())).toBe("new-note");
  await expect(palette).toHaveCount(0);
});

test("definition lookup failure uses system error colors and retries in place", async ({
  page,
}) => {
  await page.emulateMedia({ forcedColors: "active", colorScheme: "dark" });
  await openSurface(page);
  await page.evaluate(() => window.readerInteractions.failNextDictionary());
  await selectPassage(page, "section-01", "section-01-p1");
  await page.getByRole("menuitem", { name: "Define", exact: true }).click();
  const definition = page
    .getByRole("dialog")
    .filter({ has: page.getByRole("button", { name: "Close definition" }) });
  const error = definition.getByRole("alert");
  await expect(error).toBeVisible();
  await expect(error).toHaveCSS("background-color", await resolvedColor(error, "Mark"));
  await expect(error).toHaveCSS("color", await resolvedColor(error, "MarkText"));
  await error.getByRole("button", { name: "Try again" }).click();
  await expect(error).toHaveCount(0);
  await expect(definition.getByText("Original synthetic definition")).toBeVisible();
});

test("annotation write failure feedback retains Reader system colors", async ({ page }) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/tests/browser/fixtures/ui-stability.html?count=2&annotationWriteFailure");
  await page.locator(".book-card__select").first().click();
  await page.getByRole("button", { name: "Read book", exact: true }).click();
  const passage = page.frameLocator(".epub-container iframe").first().locator("#nested-anchor");
  await expect(passage).toBeVisible();

  const { canvas, canvasText } = await page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.cssText = "forced-color-adjust: none; color: CanvasText; background: Canvas";
    document.body.append(probe);
    const css = getComputedStyle(probe);
    const colors = { canvas: css.backgroundColor, canvasText: css.color };
    probe.remove();
    return colors;
  });
  const bookmark = page.getByRole("button", { name: "Bookmark", exact: true });
  await expect(bookmark).toBeEnabled();
  await bookmark.click();
  const annotationFailure = page
    .getByRole("alert")
    .filter({ hasText: "Bookmark could not be added." });
  await expect(annotationFailure).toHaveCSS("background-color", canvas);
  await expect(annotationFailure).toHaveCSS("border-top-color", canvasText);
  await expect(annotationFailure).toHaveCSS("color", canvasText);
  await annotationFailure.getByRole("button", { name: "Dismiss annotation message" }).click();

  await selectContents(passage);
  await page.getByRole("menuitemradio", { name: "yellow highlight" }).click();
  const highlightFailure = page
    .getByRole("alert")
    .filter({ hasText: "The highlight could not be saved." });
  await expect(highlightFailure).toHaveCSS("background-color", canvas);
  await expect(highlightFailure).toHaveCSS("border-top-color", canvasText);
  await expect(highlightFailure).toHaveCSS("color", canvasText);
});

test("selection, dictionary and illustration transients retire on eviction and book or archive replacement", async ({
  page,
}) => {
  await openSurface(page);
  await selectPassage(page, "section-01", "section-01-p1");
  await page.evaluate(() => window.readerInteractions.holdDictionary());
  await page.getByRole("menuitem", { name: "Define", exact: true }).click();
  await expect(
    page
      .getByRole("dialog")
      .filter({ has: page.getByRole("button", { name: "Close definition" }) }),
  ).toBeVisible();
  await page.evaluate(() =>
    window.readerInteractions.open("image-only", "continuous", "archive-b"),
  );
  await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
  await page.evaluate(() => window.readerInteractions.finishDictionary());
  await expect(
    page
      .getByRole("dialog")
      .filter({ has: page.getByRole("button", { name: "Close definition" }) }),
  ).toHaveCount(0);
  await expect(page.getByRole("menu", { name: "Highlight color" })).toHaveCount(0);
  const imageFrame = await chapter(page, "isolated");
  await imageFrame.locator("#isolated-image").focus();
  await imageFrame.locator("#isolated-image").press("Enter");
  await expect(page.getByRole("dialog", { name: "Illustration", exact: true })).toBeVisible();
  await page.evaluate(() => window.readerInteractions.open("nested-prose", "paged"));
  await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
  await expect(page.locator("[data-reader-illustration]")).toHaveCount(0);
  const nested = await chapter(page, "nested");
  await nested.locator("#note-link").click();
  await expect(page.getByRole("dialog", { name: "Footnote", exact: true })).toBeVisible();
  await page.evaluate(() => window.readerInteractions.open("long-spine"));
  await expect.poll(() => page.evaluate(() => window.readerInteractions.ready())).toBe(true);
  await expect(page.getByRole("dialog", { name: "Footnote", exact: true })).toHaveCount(0);
  expect((await page.evaluate(() => window.readerInteractions.metrics())).retiredListeners).toBe(0);
  expect(await page.evaluate(() => window.readerInteractions.errors())).toEqual([]);
  await page.evaluate(() => window.readerInteractions.dispose());
  expect((await page.evaluate(() => window.readerInteractions.metrics())).listeners).toBe(0);
});
