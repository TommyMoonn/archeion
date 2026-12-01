// @vitest-environment happy-dom

import { act, type ComponentProps } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ReaderFontPicker } from "./ReaderFontPicker";

let host: HTMLDivElement;
let root: Root;
let props: ComponentProps<typeof ReaderFontPicker>;
const pinned = [
  "Book serif (Default)",
  "Clean sans",
  "System",
  "Literata",
  "Atkinson Hyperlegible",
];
function render(changes: Partial<typeof props> = {}) {
  props = { ...props, ...changes };
  act(() => root.render(<ReaderFontPicker {...props} />));
}
function trigger() {
  return host.querySelector<HTMLButtonElement>('button[aria-label^="Reader typeface:"]')!;
}
function search() {
  return host.querySelector<HTMLInputElement>('input[role="combobox"]')!;
}
function options() {
  return [...host.querySelectorAll<HTMLElement>('[role="option"]')];
}
async function query(value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
      search(),
      value,
    );
    search().dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText" }));
  });
}
beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  props = {
    ariaLabel: "Reader typeface",
    catalogLoading: false,
    installedFamilies: [
      "Zulu",
      "Arial",
      "literata",
      "System",
      "Book serif (Default)",
      "Atkinson Hyperlegible",
    ],
    onChange: vi.fn(),
    selection: { kind: "builtin", id: "serif" },
  };
  render();
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

describe("Reader font picker", () => {
  it("presents the five pinned presets followed directly by sorted installed families without duplicate visible labels", async () => {
    act(() => trigger().click());
    expect(options().map((option) => option.textContent)).toEqual([...pinned, "Arial", "Zulu"]);
    expect(host.querySelector('[role="group"], h3, hr')).toBeNull();
    expect(props.onChange).not.toHaveBeenCalled();
  });

  it.each(["serif", "sans", "system", "literata", "atkinson"] as const)(
    "searches and selects builtin %s by pointer",
    async (id) => {
      const index = ["serif", "sans", "system", "literata", "atkinson"].indexOf(id);
      act(() => trigger().click());
      await query(pinned[index].toUpperCase());
      expect(options()).toHaveLength(1);
      act(() => options()[0].click());
      expect(props.onChange).toHaveBeenCalledExactlyOnceWith({ kind: "builtin", id });
      expect(host.querySelector('[role="listbox"]')).toBeNull();
    },
  );

  it("searches and selects an installed family by keyboard through the same update callback", async () => {
    act(() =>
      trigger().dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })),
    );
    await query("aRiAl");
    expect(options()[0].textContent).toBe("Arial");
    act(() =>
      search().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })),
    );
    expect(props.onChange).toHaveBeenCalledExactlyOnceWith({ kind: "system", family: "Arial" });
  });

  it("keeps a saved family neutral until availability settles and preserves its unavailable contextual row", async () => {
    render({
      catalogLoading: true,
      installedFamilies: [],
      selection: { kind: "system", family: "Missing Family" },
    });
    expect(trigger().textContent).toBe("Missing Family");
    act(() => trigger().click());
    await query("Missing");
    expect(host.querySelector('[role="status"][aria-label="Loading fonts"]')?.textContent).toBe("");
    render({ catalogLoading: false });
    expect(trigger().textContent).toBe("Missing Family (Unavailable)");
    expect(options()[0].getAttribute("aria-disabled")).toBe("true");
    expect(options()[0].getAttribute("aria-selected")).toBe("true");
    act(() => options()[0].click());
    expect(props.onChange).not.toHaveBeenCalled();
    await query("not found");
    expect(host.querySelector('[role="status"]')?.textContent).toBe("No fonts found.");
  });
});
