import { expect, test, type Page } from "@playwright/test";
import { resolveBuiltInAppTheme, resolveTheme } from "../../src/themes/resolveTheme";
import { shellStressThemes } from "../fixtures/themes/shellStressThemes";

const fixture = "/tests/browser/fixtures/application-font-settings.html";
const fontTrigger = (page: Page, role: "Interface" | "Display") =>
  page.getByRole("button", { name: new RegExp(`^${role} font:`) });
const fontSearch = (page: Page, role: "Interface" | "Display") =>
  page.getByRole("combobox", { name: `Search fonts for ${role} font`, exact: true });
const longFamily =
  "Long family name with multilingual 日本語 Ελληνικά and extended unbroken characters ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

function luminance(rgb: string) {
  const channels = rgb
    .match(/[\d.]+/g)!
    .slice(0, 3)
    .map(Number)
    .map((value) => {
      const channel = value / 255;
      return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
    });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}
function contrast(a: string, b: string) {
  const values = [luminance(a), luminance(b)].sort((left, right) => right - left);
  return (values[0] + 0.05) / (values[1] + 0.05);
}

async function openAppearance(page: Page, query = "") {
  await page.goto(`${fixture}${query}`);
  await expect
    .poll(() => page.evaluate(() => window.applicationFontSettingsFixture.ready))
    .toBe(true);
  await page.getByRole("button", { name: "Appearance", exact: true }).click();
  await expect(fontTrigger(page, "Interface")).toBeVisible();
}

async function selectFont(page: Page, role: "Interface" | "Display", label: string) {
  await fontTrigger(page, role).click();
  await fontSearch(page, role).fill(label);
  await page.getByRole("option", { name: label, exact: true }).click();
  await expect(fontTrigger(page, role)).toHaveText(label);
}

test("real Settings controls apply both roles, persist, search, and reset with one shared catalog", async ({
  page,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (["error", "warning"].includes(message.type())) errors.push(message.text());
  });
  await openAppearance(page);
  await expect(fontTrigger(page, "Interface")).toHaveText("Inter (Default)");
  await expect(fontTrigger(page, "Display")).toHaveText("Archeion Default");
  await fontTrigger(page, "Interface").focus();
  await page.keyboard.press("Enter");
  await expect(fontSearch(page, "Interface")).toBeFocused();
  await expect(page.getByRole("option")).toHaveText([
    "Inter (Default)",
    "Arial",
    "Georgia",
    longFamily,
    "Zulu",
  ]);
  await page.getByRole("option", { name: "Arial", exact: true }).hover();
  expect(
    await page.evaluate(
      () => window.applicationFontSettingsFixture.preferences.appearance.interfaceFont,
    ),
  ).toEqual({ kind: "default" });
  await fontSearch(page, "Interface").fill("aRiAl");
  await page.keyboard.press("Enter");
  await expect(fontTrigger(page, "Interface")).toHaveText("Arial");
  await expect(fontTrigger(page, "Interface")).toBeFocused();
  await selectFont(page, "Display", "Use interface font");
  await selectFont(page, "Interface", "Georgia");
  await expect
    .poll(() =>
      page.evaluate(() =>
        getComputedStyle(document.documentElement).getPropertyValue("--font-display"),
      ),
    )
    .toContain('"Georgia"');
  await fontTrigger(page, "Display").click();
  await expect(page.getByRole("option")).toHaveText([
    "Use interface font",
    "Archeion Default",
    "Arial",
    "Georgia",
    longFamily,
    "Zulu",
  ]);
  await page.keyboard.press("Escape");
  await selectFont(page, "Display", "Arial");
  await page.reload();
  await page.getByRole("button", { name: "Appearance", exact: true }).click();
  await expect(fontTrigger(page, "Interface")).toHaveText("Georgia");
  await expect(fontTrigger(page, "Display")).toHaveText("Arial");
  const settingsSearch = page.getByRole("searchbox", { name: "Search settings", exact: true });
  await settingsSearch.fill("interface font");
  await expect(fontTrigger(page, "Interface")).toBeVisible();
  await expect(
    page.getByRole("region", { name: "Appearance settings search results" }),
  ).toBeVisible();
  await settingsSearch.fill("display font");
  await expect(fontTrigger(page, "Display")).toBeVisible();
  await selectFont(page, "Display", "Use interface font");
  await settingsSearch.fill("");
  await page.getByRole("button", { name: "Reset appearance", exact: true }).click();
  await expect(fontTrigger(page, "Interface")).toHaveText("Inter (Default)");
  await expect(fontTrigger(page, "Display")).toHaveText("Archeion Default");
  expect(await page.evaluate(() => window.applicationFontSettingsFixture.providerCalls)).toBe(1);
  expect(errors).toEqual([]);
});

test("Settings selectors keep their width while font metrics and the catalog resolve", async ({
  page,
}) => {
  await openAppearance(page, "?pending");

  const selectors = [
    page.getByRole("combobox", { name: "App themes" }),
    fontTrigger(page, "Interface"),
    fontTrigger(page, "Display"),
  ];
  const readWidths = () =>
    Promise.all(
      selectors.map((selector) => selector.evaluate((node) => node.getBoundingClientRect().width)),
    );
  const initialWidths = await readWidths();
  for (const width of initialWidths) expect(Math.abs(width - 240)).toBeLessThanOrEqual(1);

  await page.evaluate(() => document.documentElement.style.setProperty("--font-ui", "monospace"));
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
  for (const [index, width] of (await readWidths()).entries()) {
    expect(Math.abs(width - initialWidths[index])).toBeLessThanOrEqual(1);
  }

  const interfacePicker = page.getByRole("group", { name: "Interface font", exact: true });
  const interfaceTrigger = fontTrigger(page, "Interface");
  const triggerWidth = await interfaceTrigger.evaluate(
    (element) => element.getBoundingClientRect().width,
  );
  await interfaceTrigger.click();
  const popover = interfacePicker.locator(".font-picker__popover");
  await expect(popover).toBeVisible();
  const initialPopoverWidth = await popover.evaluate(
    (element) => element.getBoundingClientRect().width,
  );
  expect(Math.abs(initialPopoverWidth - triggerWidth)).toBeLessThanOrEqual(1);

  await page.evaluate(() => window.applicationFontSettingsFixture.releaseCatalog());
  await expect(fontTrigger(page, "Interface")).not.toHaveAttribute("aria-busy", "true");
  await expect
    .poll(() => popover.evaluate((element) => element.getBoundingClientRect().width))
    .toBeCloseTo(initialPopoverWidth, 0);
  expect(
    await popover
      .getByRole("option", { name: longFamily, exact: true })
      .locator("span")
      .evaluate((element) => element.scrollWidth <= element.clientWidth),
  ).toBe(true);
  for (const [index, width] of (await readWidths()).entries()) {
    expect(Math.abs(width - initialWidths[index])).toBeLessThanOrEqual(1);
  }
});

test("Appearance theme group and font rows reflow while live preferences change", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await openAppearance(page, "?theme-choice");
  const theme = page.getByRole("combobox", { name: "App themes" });
  const manage = page.getByRole("button", { name: "Manage themes" });
  const density = page.getByRole("radiogroup", { name: "Display density" });
  const motion = page.getByRole("switch", { name: "Animations" });
  const root = page.locator("html");
  const mainColor = () => root.evaluate((node) => node.style.getPropertyValue("--surface-main"));
  const chooseTheme = async (label: string) => {
    await theme.click();
    await page.getByRole("option", { name: label, exact: true }).click();
    await expect(theme).toHaveText(label);
  };

  await expect(manage).not.toHaveAttribute("aria-disabled", "true");
  await chooseTheme("Archeion Light");
  await expect.poll(mainColor).toBe(resolveBuiltInAppTheme("light").tokens.main);
  await chooseTheme(shellStressThemes.distinct.name);
  await expect.poll(mainColor).toBe(resolveTheme(shellStressThemes.distinct).app.tokens.main);
  await density.getByRole("radio", { name: "Compact" }).click();
  await expect(root).toHaveAttribute("data-density", "compact");
  await motion.click();
  await expect(root).toHaveAttribute("data-motion", "on");

  for (const width of [1100, 760, 320]) {
    await page.setViewportSize({ width, height: 900 });
    for (const [name, control] of [
      ["App themes", theme],
      ["Interface font", fontTrigger(page, "Interface")],
      ["Display font", fontTrigger(page, "Display")],
    ] as const) {
      const row = page.getByRole("group", { name, exact: true });
      const bounds = (await row.boundingBox())!;
      const box = (await control.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(bounds.x - 1);
      expect(box.x + box.width).toBeLessThanOrEqual(bounds.x + bounds.width + 1);
      if (width === 1100) {
        expect(Math.abs(box.width - 240)).toBeLessThanOrEqual(1);
      } else if (name !== "App themes") {
        expect(Math.abs(box.width - bounds.width)).toBeLessThanOrEqual(1);
      }
      if (name === "App themes") {
        const action = (await manage.boundingBox())!;
        expect(action.x).toBeGreaterThanOrEqual(box.x + box.width);
        expect(action.x + action.width).toBeLessThanOrEqual(bounds.x + bounds.width + 1);
        expect(Math.abs(action.y + action.height / 2 - box.y - box.height / 2)).toBeLessThanOrEqual(
          1,
        );
      }
    }
    const content = page.getByRole("region", { name: "Settings content" });
    expect(await content.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  }

  await page.getByRole("button", { name: "Reset appearance", exact: true }).click();
  await expect(theme).toHaveText("Archeion Dark");
  await expect.poll(mainColor).toBe(resolveBuiltInAppTheme("dark").tokens.main);
  await expect(root).toHaveAttribute("data-density", "comfortable");
  await expect(root).toHaveAttribute("data-motion", "off");
});

test("pending catalog does not mislabel a saved family and unavailable choices remain preserved", async ({
  page,
}) => {
  await openAppearance(page, "?missing&pending");
  await expect(fontTrigger(page, "Interface")).toHaveText("Arial");
  await expect(fontTrigger(page, "Display")).toHaveText("Missing Display");
  await expect(fontTrigger(page, "Display")).toHaveAttribute("aria-busy", "true");
  await fontTrigger(page, "Display").click();
  await fontSearch(page, "Display").fill("Missing");
  await expect(
    page
      .locator(".font-picker__popover")
      .getByRole("status", { name: "Loading fonts", exact: true }),
  ).toBeVisible();
  await page.evaluate(() => window.applicationFontSettingsFixture.releaseCatalog());
  const missing = page.getByRole("option", { name: "Missing Display (Unavailable)" });
  await expect(missing).toHaveAttribute("aria-disabled", "true");
  await expect(missing).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Escape");
  await expect(fontTrigger(page, "Interface")).toHaveText("Arial");
  await expect(fontTrigger(page, "Display")).toHaveText("Missing Display (Unavailable)");
  expect(
    await page.evaluate(
      () => window.applicationFontSettingsFixture.preferences.appearance.displayFont,
    ),
  ).toEqual({ kind: "system", family: "Missing Display" });
  await selectFont(page, "Display", "Archeion Default");
  await expect(fontTrigger(page, "Interface")).toHaveText("Arial");
});

for (const scenario of [
  {
    name: "narrow-light",
    width: 320,
    height: 740,
    forced: false,
    rtl: false,
    query: "?light",
    zoom: false,
  },
  {
    name: "rtl-forced-colors",
    width: 760,
    height: 800,
    forced: true,
    rtl: true,
    query: "",
    zoom: false,
  },
  {
    name: "compact-200-percent-text",
    width: 1280,
    height: 1000,
    forced: false,
    rtl: false,
    query: "?compact",
    zoom: true,
  },
]) {
  test(`font controls remain usable with long labels in ${scenario.name}`, async ({ page }) => {
    await page.setViewportSize({ width: scenario.width, height: scenario.height });
    await page.emulateMedia({
      forcedColors: scenario.forced ? "active" : "none",
      reducedMotion: "reduce",
    });
    await openAppearance(page, scenario.query);
    if (scenario.zoom) {
      const originalSize = await fontTrigger(page, "Interface").evaluate((trigger) =>
        parseFloat(getComputedStyle(trigger).fontSize),
      );
      await page.evaluate(() => {
        const root = document.documentElement;
        // All typography size tokens use rem. Enlarge text without transforming coordinates.
        root.style.fontSize = `${parseFloat(getComputedStyle(root).fontSize) * 2}px`;
      });
      const enlargedSize = await fontTrigger(page, "Interface").evaluate((trigger) =>
        parseFloat(getComputedStyle(trigger).fontSize),
      );
      expect(enlargedSize).toBe(originalSize * 2);
    }
    if (scenario.rtl)
      await page.evaluate(() => {
        document.documentElement.dir = "rtl";
      });
    await selectFont(page, "Interface", longFamily);
    await expect(fontTrigger(page, "Interface")).toHaveAccessibleDescription(longFamily);
    await fontTrigger(page, "Interface").focus();
    await page.keyboard.press("Enter");
    await fontSearch(page, "Interface").fill("Long family");
    await page.keyboard.press("ArrowDown");
    await expect(fontSearch(page, "Interface")).toBeFocused();
    const popover = page.locator(".font-picker__popover");
    const box = (await popover.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(7);
    expect(box.x + box.width).toBeLessThanOrEqual(scenario.width - 7);
    expect(box.y).toBeGreaterThanOrEqual(7);
    expect(box.y + box.height).toBeLessThanOrEqual(scenario.height - 7);
    expect(
      await page.getByRole("option").evaluate((option) => {
        const label = option.firstElementChild!;
        return label.scrollWidth <= label.clientWidth;
      }),
    ).toBe(true);
    if (scenario.forced) {
      expect(
        await page
          .locator('[data-keyboard-navigation] [role="option"][data-highlighted]')
          .evaluate((option) => parseFloat(getComputedStyle(option).outlineWidth)),
      ).toBeGreaterThanOrEqual(2);
      const colors = await page
        .locator('[data-keyboard-navigation] [role="option"][data-highlighted]')
        .evaluate((option) => ({
          label: getComputedStyle(option.firstElementChild!).color,
          row: getComputedStyle(option).color,
          background: getComputedStyle(option).backgroundColor,
          marker: getComputedStyle(option.querySelector(".icon-slot")!).color,
          markerAdjustment: getComputedStyle(option.querySelector(".icon-slot")!).forcedColorAdjust,
        }));
      expect(colors.label, JSON.stringify(colors)).toBe(colors.row);
      expect(colors.marker).toBe(colors.row);
      expect(colors.markerAdjustment).toBe("none");
      expect(
        contrast(colors.label, colors.background),
        JSON.stringify(colors),
      ).toBeGreaterThanOrEqual(4.5);
    }
    await page.keyboard.press("Escape");
    await expect(fontTrigger(page, "Interface")).toBeFocused();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
      true,
    );
    await page.getByRole("button", { name: "Reset appearance", exact: true }).click();
    await expect(fontTrigger(page, "Interface")).toHaveText("Inter (Default)");
  });
}

test("font rows and keyboard indicators retain contrast in both built-in appearances", async ({
  page,
}, testInfo) => {
  for (const query of ["", "?light"]) {
    await openAppearance(page, query);
    await fontTrigger(page, "Interface").focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("ArrowDown");
    const colors = await page.evaluate(() => {
      const popover = document.querySelector(".font-picker__popover")!;
      const active = document.querySelector(
        '[data-keyboard-navigation] [role="option"][data-highlighted]',
      )!;
      const normal = document.querySelector('[role="option"]:not([data-highlighted])')!;
      const content = document.querySelector(".settings-window")!;
      const description = document.querySelector(
        '[data-setting-id="appearance.interface-font"] .settings-row__description',
      )!;
      return {
        background: getComputedStyle(popover).backgroundColor,
        text: getComputedStyle(normal).color,
        activeBackground: getComputedStyle(active).backgroundColor,
        ring: getComputedStyle(active).outlineColor,
        description: getComputedStyle(description).color,
        content: getComputedStyle(content).backgroundColor,
      };
    });
    const ratios = {
      optionText: contrast(colors.text, colors.background),
      keyboardIndicator: contrast(colors.ring, colors.activeBackground),
      description: contrast(colors.description, colors.content),
    };
    await testInfo.attach(query ? "light-contrast" : "dark-contrast", {
      body: JSON.stringify({ colors, ratios }, null, 2),
      contentType: "application/json",
    });
    expect(ratios.optionText, JSON.stringify({ colors, ratios })).toBeGreaterThanOrEqual(4.5);
    expect(ratios.keyboardIndicator, JSON.stringify({ colors, ratios })).toBeGreaterThanOrEqual(3);
    expect(ratios.description, JSON.stringify({ colors, ratios })).toBeGreaterThanOrEqual(4.5);
  }
});

test("the default Reader font picker in Settings uses the application palette", async ({
  page,
}) => {
  await openAppearance(page, "?light");
  const popup = page.locator('[data-slot="combobox-content"]');
  const interfaceTrigger = fontTrigger(page, "Interface");
  const applicationTriggerColor = await interfaceTrigger.evaluate(
    (element) => getComputedStyle(element).backgroundColor,
  );
  await interfaceTrigger.click();
  await expect(popup).toBeVisible();
  const applicationPopupColor = await popup.evaluate(
    (element) => getComputedStyle(element).backgroundColor,
  );
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Reader", exact: true }).click();
  const readerTrigger = page.getByRole("button", { name: /^Reader font family:/ });
  await expect(readerTrigger).toHaveCSS("background-color", applicationTriggerColor);
  await readerTrigger.click();
  const search = page.getByRole("combobox", { name: "Search fonts for Reader font family" });
  await expect(search).toBeFocused();
  await expect(search).toHaveCSS("color-scheme", "light");
  await expect(popup).toHaveCSS("background-color", applicationPopupColor);
});

test("Settings keeps navigation and row layout stable while searching and resizing", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1100, height: 760 });
  await page.goto(fixture);
  const navigation = page.getByRole("navigation", { name: "Settings sections" });
  const search = page.getByRole("searchbox", { name: "Search settings" });
  const content = page.getByRole("region", { name: "Settings content" });
  const general = navigation.getByRole("button", { name: "General", exact: true });
  const startup = page.getByRole("group", { name: "Startup behavior", exact: true });
  await expect(general).toHaveAttribute("aria-current", "page");
  await expect(startup).toBeVisible();
  const selected = await general.evaluate((node) => {
    const style = getComputedStyle(node);
    const swatch = document.createElement("span");
    swatch.style.backgroundColor = "var(--surface-raised)";
    document.body.append(swatch);
    const fill = getComputedStyle(swatch).backgroundColor;
    swatch.remove();
    return { background: style.backgroundColor, fill, leftBorder: style.borderInlineStartWidth };
  });
  expect(selected.background).toBe(selected.fill);
  expect(selected.leftBorder).toBe("0px");
  const wide = await startup.boundingBox();
  const label = startup.locator("strong");
  const control = startup.getByRole("combobox");
  await expect(control).toHaveCSS("width", "240px");
  expect((await control.boundingBox())!.x).toBeGreaterThan((await label.boundingBox())!.x);
  const before = await content.boundingBox();
  await search.fill("no such preference 87123");
  await expect(page.getByText("No settings found for “no such preference 87123”.")).toBeVisible();
  expect(await content.boundingBox()).toEqual(before);
  await search.fill("");
  await expect(startup).toBeVisible();
  expect(await startup.boundingBox()).toEqual(wide);
  await page.setViewportSize({ width: 600, height: 600 });
  await expect(control).toBeVisible();
  expect((await control.boundingBox())!.y).toBeGreaterThan((await label.boundingBox())!.y);
  expect(
    await page.evaluate(() => ({
      height: document.documentElement.scrollHeight,
      viewport: innerHeight,
      width: document.documentElement.scrollWidth,
      viewportWidth: innerWidth,
    })),
  ).toEqual({ height: 600, viewport: 600, width: 600, viewportWidth: 600 });
  await content.evaluate((node) => {
    node.scrollTop = node.scrollHeight;
  });
  await expect
    .poll(() =>
      content.evaluate((node) => node.scrollTop + node.clientHeight >= node.scrollHeight - 1),
    )
    .toBe(true);
  await navigation.getByRole("button", { name: "Appearance", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Appearance", exact: true })).toBeVisible();
  await expect.poll(() => content.evaluate((node) => node.scrollTop)).toBe(0);
});
