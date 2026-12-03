// @vitest-environment happy-dom
// @vitest-environment-options {"settings":{"enableIframePageLoading":true}}

import { activateSelectOption } from "../../test/activateSelectOption";
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Dialog } from "../../components/Dialog";
import type { KeyboardPreferences } from "../../types/keyboard";
import { defaultReaderSettings, type ReaderSettings } from "../../types/reader";
import type { ThemeCatalogEntry } from "../../themes/themeCatalogReadModel";
import {
  activeTransientSurfaceKind,
  resetTransientSurfaceOwnershipForTests,
} from "../../utils/transientSurfaceOwnership";
import type { AppCommand } from "../commands/appCommands";
import { resolveKeyboardCommand } from "../commands/commandResolver";
import { ReaderContentDocumentRegistry } from "./readerContentDocumentRegistry";
import type { ReaderPublicationLayoutCapability } from "./readerSession";
import { ReaderSettingsPanel } from "./ReaderSettingsPanel";
import { ReaderSideSurfaceLayer } from "./ReaderSideSurfaceLayer";
import { createInstalledFontCatalog } from "../../storage/installedFontCatalog";

let root: Root | null = null;
let container: HTMLDivElement | null = null;

const keyboardPreferences: KeyboardPreferences = { shortcuts: {} };

const basePanelProps = {
  presentation: "archeion" as const,
  presentationStatus: "idle" as const,
  onPresentationCommit: vi.fn(),
  onPresentationRetry: vi.fn(),
  layoutCapability: "reflowable" as ReaderPublicationLayoutCapability,
  onReaderThemeCommit: vi.fn(),
  onReaderThemeOpen: vi.fn(),
  onSettingsCommit: vi.fn(),
  persistenceFailed: false,
  readerThemeCatalogError: null,
  readerThemeEntries: [],
  readerThemeSelection: { kind: "builtin", id: "dark" } as const,
  settings: { ...defaultReaderSettings },
};

afterEach(async () => {
  if (root) {
    await act(async () => root?.unmount());
  }
  resetTransientSurfaceOwnershipForTests();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  root = null;
  container = null;
});

function createContainer() {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  return container;
}

async function renderPanel(persistenceFailed = false) {
  const host = createContainer();
  const onClose = vi.fn();
  const onReaderThemeCommit = vi.fn();

  await act(async () => {
    root?.render(
      <ReaderSideSurfaceLayer onDismiss={onClose}>
        <ReaderSettingsPanel
          {...basePanelProps}
          onClose={onClose}
          onReaderThemeCommit={onReaderThemeCommit}
          persistenceFailed={persistenceFailed}
        />
      </ReaderSideSurfaceLayer>,
    );
  });

  return { container: host, onClose, onReaderThemeCommit };
}

function settingLabels(host: HTMLElement): string[] {
  return [...host.querySelectorAll<HTMLElement>('[role="group"][aria-labelledby]')].map(
    (group) =>
      document.getElementById(group.getAttribute("aria-labelledby") ?? "")?.textContent?.trim() ??
      "",
  );
}

function ControlledPanel({ onClose }: { onClose: () => void }) {
  const [open, setOpen] = useState(true);
  return open ? (
    <ReaderSideSurfaceLayer
      onDismiss={() => {
        onClose();
        setOpen(false);
      }}
    >
      <ReaderSettingsPanel
        {...basePanelProps}
        onClose={() => {
          onClose();
          setOpen(false);
        }}
      />
    </ReaderSideSurfaceLayer>
  ) : null;
}

function PanelWithModal({
  onModalClose,
  onPanelClose,
}: {
  onModalClose: () => void;
  onPanelClose: () => void;
}) {
  const [panelOpen, setPanelOpen] = useState(true);
  const [modalOpen, setModalOpen] = useState(false);

  return (
    <>
      {panelOpen ? (
        <ReaderSideSurfaceLayer
          onDismiss={() => {
            onPanelClose();
            setPanelOpen(false);
          }}
        >
          <ReaderSettingsPanel
            {...basePanelProps}
            onClose={() => {
              onPanelClose();
              setPanelOpen(false);
            }}
          />
        </ReaderSideSurfaceLayer>
      ) : null}
      <button onClick={() => setModalOpen(true)} type="button">
        Open modal
      </button>
      {modalOpen ? (
        <Dialog
          onClose={() => {
            onModalClose();
            setModalOpen(false);
          }}
          title="Reader modal"
        >
          <button type="button">Modal action</button>
        </Dialog>
      ) : null}
    </>
  );
}

function mountedFrame(): HTMLIFrameElement {
  const frame = document.createElement("iframe");
  document.body.append(frame);
  Object.defineProperty(frame.contentWindow, "frameElement", {
    configurable: true,
    value: frame,
  });
  return frame;
}

function command(id: string, scope: AppCommand["scope"]): AppCommand {
  return {
    configuration: "configurable",
    defaultBinding: { alt: false, key: "k", primary: true, shift: false },
    execute: vi.fn(),
    group: "Reader",
    id,
    label: id,
    scope,
  };
}

function keyboardEvent(target: Element): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    bubbles: true,
    cancelable: true,
    ctrlKey: true,
    key: "k",
  });
  target.dispatchEvent(event);
  return event;
}

describe("ReaderSettingsPanel", () => {
  it("commits book layout with pointer and arrow keys independently of global settings", async () => {
    const host = createContainer();
    const commit = vi.fn();
    await act(async () =>
      root?.render(
        <ReaderSettingsPanel {...basePanelProps} onClose={vi.fn()} onPresentationCommit={commit} />,
      ),
    );
    const group = host.querySelector<HTMLElement>('[role="radiogroup"][aria-label="Book layout"]')!;
    const options = group.querySelectorAll<HTMLButtonElement>('[role="radio"]');
    expect(options[0].getAttribute("aria-checked")).toBe("true");
    expect(options[0].tabIndex).toBe(0);
    expect(options[1].tabIndex).toBe(-1);
    await act(async () => options[1].click());
    expect(commit).toHaveBeenLastCalledWith("publisher");
    await act(async () =>
      group.dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }),
      ),
    );
    expect(commit).toHaveBeenLastCalledWith("publisher");
    expect(document.activeElement).toBe(options[1]);
    expect(basePanelProps.onSettingsCommit).not.toHaveBeenCalled();
  });

  it("announces a failed book-layout save and exposes retry without showing it for fixed layout", async () => {
    const host = createContainer();
    const retry = vi.fn();
    await act(async () =>
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          onClose={vi.fn()}
          presentationStatus="failed"
          onPresentationRetry={retry}
        />,
      ),
    );
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      "The saved layout has been restored",
    );
    await act(async () =>
      [...host.querySelectorAll<HTMLButtonElement>("button")]
        .find((button) => button.textContent === "Retry saving book layout")!
        .click(),
    );
    expect(retry).toHaveBeenCalledOnce();
    await act(async () =>
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          onClose={vi.fn()}
          layoutCapability="fixed-layout"
        />,
      ),
    );
    expect(host.querySelector('[aria-label="Book layout"]')).toBeNull();
  });

  it("loads the shared catalog once and keeps font size and line spacing independent of typeface", async () => {
    const provider = vi.fn(async () => ["Arial"]);
    const fontCatalog = createInstalledFontCatalog(provider);
    const commits = vi.fn();
    function TypographyPanel() {
      const [settings, setSettings] = useState<ReaderSettings>({ ...defaultReaderSettings });
      return (
        <ReaderSettingsPanel
          {...basePanelProps}
          fontCatalog={fontCatalog}
          onClose={vi.fn()}
          settings={settings}
          onSettingsCommit={(next) => {
            commits(next);
            setSettings(next);
          }}
        />
      );
    }
    const host = createContainer();
    await act(async () => {
      root?.render(<TypographyPanel />);
      await fontCatalog.load();
    });
    await act(async () =>
      host.querySelector<HTMLButtonElement>('button[aria-label^="Reader typeface:"]')!.click(),
    );
    await act(async () =>
      [...host.querySelectorAll<HTMLButtonElement>('[role="option"]')]
        .find((option) => option.textContent === "Arial")!
        .click(),
    );
    expect(commits).toHaveBeenLastCalledWith(
      expect.objectContaining({
        fontFamily: { kind: "system", family: "Arial" },
        fontSize: 18,
        lineHeight: 1.6,
      }),
    );
    await act(async () =>
      host.querySelector<HTMLButtonElement>('button[aria-label="Increase text size"]')!.click(),
    );
    expect(commits).toHaveBeenLastCalledWith(
      expect.objectContaining({
        fontFamily: { kind: "system", family: "Arial" },
        fontSize: 19,
        lineHeight: 1.6,
      }),
    );
    await act(async () =>
      [...host.querySelectorAll<HTMLButtonElement>('[role="radio"]')]
        .find((button) => button.textContent === "Airy")!
        .click(),
    );
    expect(commits).toHaveBeenLastCalledWith(
      expect.objectContaining({
        fontFamily: { kind: "system", family: "Arial" },
        fontSize: 19,
        lineHeight: 2,
      }),
    );
    await act(async () =>
      host.querySelector<HTMLButtonElement>('button[aria-label^="Reader typeface:"]')!.click(),
    );
    expect(provider).toHaveBeenCalledOnce();
  });

  it("does not enumerate fonts while content controls are unavailable", async () => {
    const provider = vi.fn(async () => ["Arial"]);
    const fontCatalog = createInstalledFontCatalog(provider);
    createContainer();
    await act(async () =>
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          fontCatalog={fontCatalog}
          layoutCapability="fixed-layout"
          onClose={vi.fn()}
        />,
      ),
    );
    expect(provider).not.toHaveBeenCalled();
  });

  it("keeps the full current control set for reflowable publications", async () => {
    const rendered = await renderPanel();

    expect(settingLabels(rendered.container)).toEqual([
      "Reading mode",
      "Reader theme",
      "Book layout",
      "Typeface",
      "Text size",
      "Line spacing",
      "Page width",
      "Progress bar",
    ]);
  });

  it("offers reading widths in increasing order and commits the semantic value", async () => {
    const host = createContainer();
    const onSettingsCommit = vi.fn();

    await act(async () => {
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          onClose={vi.fn()}
          onSettingsCommit={onSettingsCommit}
        />,
      );
    });

    const widthGroup = [...host.querySelectorAll<HTMLElement>('[role="radiogroup"]')].find(
      (group) => group.getAttribute("aria-label") === "Reader page width",
    )!;
    const options = [...widthGroup.querySelectorAll<HTMLButtonElement>('[role="radio"]')];

    expect(options.map((option) => option.textContent)).toEqual([
      "Narrow",
      "Comfortable",
      "Wide",
      "Full",
    ]);
    expect(options[1]?.getAttribute("aria-checked")).toBe("true");

    await act(async () => options[2]?.click());

    expect(onSettingsCommit).toHaveBeenCalledWith({
      ...defaultReaderSettings,
      readingWidth: "wide",
    });
  });

  it("omits unsafe controls for fixed-layout publications and explains the limitation", async () => {
    const host = createContainer();

    await act(async () => {
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          layoutCapability="fixed-layout"
          onClose={vi.fn()}
        />,
      );
    });

    expect(settingLabels(host)).toEqual(["Progress bar"]);
    expect(host.textContent).toContain("This fixed-layout book keeps its publisher-designed pages");
    expect(host.textContent).toContain(
      "Typeface, text size, line spacing, page width, theme, and reading mode are unavailable",
    );
    expect(host.querySelector('[aria-label="Reader typeface"]')).toBeNull();
    expect(host.querySelector('[aria-label="Reader theme"]')).toBeNull();
  });

  it("restores reflowable controls without changing stored preferences", async () => {
    const host = createContainer();
    const onSettingsCommit = vi.fn();
    const settings = {
      ...defaultReaderSettings,
      fontSize: 22,
      mode: "continuous" as const,
    };
    const render = async (layoutCapability: ReaderPublicationLayoutCapability) => {
      await act(async () => {
        root?.render(
          <ReaderSettingsPanel
            {...basePanelProps}
            layoutCapability={layoutCapability}
            onClose={vi.fn()}
            onSettingsCommit={onSettingsCommit}
            settings={settings}
          />,
        );
      });
    };

    await render("fixed-layout");
    expect(host.textContent).not.toContain("22px");
    expect(onSettingsCommit).not.toHaveBeenCalled();

    await render("reflowable");
    expect(host.textContent).toContain("22px");
    expect(
      [...host.querySelectorAll<HTMLButtonElement>("button")]
        .find((button) => button.textContent === "Continuous")
        ?.getAttribute("aria-checked"),
    ).toBe("true");
    expect(onSettingsCommit).not.toHaveBeenCalled();
  });

  it("focuses the close control when the panel opens", async () => {
    const rendered = await renderPanel();
    const close = rendered.container.querySelector<HTMLButtonElement>(
      'button[aria-label="Close reader settings"]',
    );

    expect(rendered.container.querySelector('aside[aria-label="Reader settings"]')).not.toBeNull();
    expect(rendered.container.querySelector("[data-reader-panel-header]")?.textContent).toContain(
      "Appearance",
    );
    expect(document.activeElement).toBe(close);
  });

  it("keeps successful automatic persistence silent", async () => {
    const rendered = await renderPanel();

    expect(rendered.container.textContent).not.toContain("Saved automatically");
    expect(rendered.container.querySelector('[role="alert"]')).toBeNull();
    expect(rendered.container.querySelector('[role="status"]')).toBeNull();
  });

  it("announces persistence failures as an alert", async () => {
    const rendered = await renderPanel(true);

    expect(rendered.container.querySelector('[role="alert"]')?.textContent).toContain(
      "Settings could not be saved",
    );
  });

  it("announces reader theme catalog failures through the existing alert surface", async () => {
    const host = createContainer();

    await act(async () => {
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          onClose={vi.fn()}
          readerThemeCatalogError="Themes could not be refreshed"
        />,
      );
    });

    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      "Themes could not be refreshed",
    );
  });

  it("keeps appearance-save feedback authoritative over background theme refresh feedback", async () => {
    const host = createContainer();

    await act(async () => {
      root?.render(
        <ReaderSettingsPanel
          {...basePanelProps}
          onClose={vi.fn()}
          persistenceFailed
          readerThemeCatalogError="Themes were refreshed, but the active appearance could not be updated."
        />,
      );
    });

    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      "Settings could not be saved",
    );
    expect(host.querySelector('[role="alert"]')?.textContent).not.toContain(
      "Themes were refreshed",
    );
  });

  it("uses the shared archive reader-theme selection", async () => {
    const rendered = await renderPanel();
    const select = rendered.container.querySelector<HTMLButtonElement>('[role="combobox"]')!;

    await act(async () => select.click());
    const sepia = Array.from(
      rendered.container.querySelectorAll<HTMLElement>('[role="option"]'),
    ).find((button) => button.textContent === "Sepia")!;
    await act(async () => activateSelectOption(sepia));

    expect(rendered.onReaderThemeCommit).toHaveBeenCalledWith({ kind: "builtin", id: "sepia" });
    expect(rendered.onClose).not.toHaveBeenCalled();
    expect(rendered.container.textContent?.match(/Reader theme/g)).toHaveLength(1);
  });

  it("requests freshness on reader-theme entry and preserves the open selection while options update", async () => {
    const host = createContainer();
    const onReaderThemeOpen = vi.fn();
    const render = async (
      entries: readonly ThemeCatalogEntry[] = basePanelProps.readerThemeEntries,
      readerThemeCatalogError: string | null = null,
    ) => {
      await act(async () => {
        root?.render(
          <ReaderSettingsPanel
            {...basePanelProps}
            onClose={vi.fn()}
            onReaderThemeOpen={onReaderThemeOpen}
            readerThemeCatalogError={readerThemeCatalogError}
            readerThemeEntries={entries}
          />,
        );
      });
    };
    await render();
    const select = host.querySelector<HTMLButtonElement>('button[aria-label="Reader theme"]')!;

    await act(async () => select.click());
    expect(onReaderThemeOpen).toHaveBeenCalledOnce();
    expect(select.getAttribute("aria-expanded")).toBe("true");

    await render([
      {
        applicable: true,
        capabilities: { application: true, reader: true },
        diagnostics: [],
        id: "moon-ink",
        manifest: {
          app: { accent: "#8fc1e3" },
          base: "dark",
          id: "moon-ink",
          name: "Moon Ink",
          reader: { base: "sepia", link: "#765b34" },
          schemaVersion: 1,
        },
        name: "Moon Ink",
        origin: "custom",
        packageId: "moon-ink",
        status: "valid",
      },
    ]);

    expect(select.getAttribute("aria-expanded")).toBe("true");
    expect(host.textContent).toContain("Moon Ink");
    expect(select.textContent).toContain("Dark");

    await render([], "Themes could not be refreshed. Reload themes to try again.");
    expect(select.getAttribute("aria-expanded")).toBe("true");
    expect(select.textContent).toContain("Dark");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      "Themes could not be refreshed",
    );
  });

  it("associates each visible setting label with its control group", async () => {
    const rendered = await renderPanel();
    const groups = [
      ...rendered.container.querySelectorAll<HTMLElement>('[role="group"][aria-labelledby]'),
    ];

    expect(groups.length).toBeGreaterThan(0);
    for (const group of groups) {
      expect(group.getAttribute("role")).toBe("group");
      const labelId = group.getAttribute("aria-labelledby");
      expect(labelId).toBeTruthy();
      expect(document.getElementById(labelId!)?.textContent?.trim()).not.toBe("");
    }
  });

  it("registers the rendered aside as one reader-panel and removes ownership on unmount", async () => {
    const rendered = await renderPanel();
    const panel = rendered.container.querySelector<HTMLElement>(
      'aside[aria-label="Reader settings"]',
    )!;

    const layer = rendered.container.querySelector<HTMLElement>("[data-reader-side-layer]")!;
    expect(panel.dataset.applicationTransient).toBeUndefined();
    expect(layer.dataset.applicationTransient).toBe("reader-panel");
    expect(activeTransientSurfaceKind()).toBe("reader-panel");

    await act(async () => root?.unmount());
    root = null;

    expect(layer.dataset.applicationTransient).toBeUndefined();
    expect(activeTransientSurfaceKind()).toBeNull();
  });

  it("does not duplicate ownership or global listeners when settings values rerender", async () => {
    createContainer();
    const onClose = vi.fn();
    const addEventListener = vi.spyOn(window, "addEventListener");

    async function render(settings: ReaderSettings) {
      await act(async () => {
        root?.render(
          <ReaderSideSurfaceLayer onDismiss={onClose}>
            <ReaderSettingsPanel {...basePanelProps} onClose={onClose} settings={settings} />
          </ReaderSideSurfaceLayer>,
        );
      });
    }

    await render({ ...defaultReaderSettings });
    await render({ ...defaultReaderSettings, fontSize: defaultReaderSettings.fontSize + 1 });

    expect(
      addEventListener.mock.calls.filter(
        ([type, , options]) => type === "keydown" && options === true,
      ),
    ).toHaveLength(1);

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { cancelable: true, key: "Escape" }));
    });

    expect(onClose).toHaveBeenCalledOnce();
  });

  it("claims parent-document Escape once before lower reader handling", async () => {
    const host = createContainer();
    const onClose = vi.fn();
    await act(async () => root?.render(<ControlledPanel onClose={onClose} />));
    const lowerReaderClose = vi.fn();
    window.addEventListener("keydown", lowerReaderClose, true);
    const event = new KeyboardEvent("keydown", { cancelable: true, key: "Escape" });

    await act(async () => window.dispatchEvent(event));

    expect(event.defaultPrevented).toBe(true);
    expect(onClose).toHaveBeenCalledOnce();
    expect(lowerReaderClose).not.toHaveBeenCalled();
    expect(host.querySelector('aside[aria-label="Reader settings"]')).toBeNull();
    expect(activeTransientSurfaceKind()).toBeNull();
    window.removeEventListener("keydown", lowerReaderClose, true);
  });

  it("claims EPUB-document Escape before reader-local fallbacks", async () => {
    const host = createContainer();
    const onClose = vi.fn();
    await act(async () => root?.render(<ControlledPanel onClose={onClose} />));
    const frame = mountedFrame();
    const chapter = frame.contentDocument!;
    const onEscape = vi.fn(() => true);
    const onContentKeyDown = vi.fn(() => true);
    const onKeyDown = vi.fn();
    const registry = new ReaderContentDocumentRegistry();
    registry.updateOptions({ onContentKeyDown, onEscape, onKeyDown });
    registry.bind({ document: chapter, window: frame.contentWindow! });
    const event = new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      key: "Escape",
    });

    await act(async () => chapter.dispatchEvent(event));

    expect(event.defaultPrevented).toBe(true);
    expect(onClose).toHaveBeenCalledOnce();
    expect(onEscape).not.toHaveBeenCalled();
    expect(onContentKeyDown).not.toHaveBeenCalled();
    expect(onKeyDown).not.toHaveBeenCalled();
    expect(host.querySelector('aside[aria-label="Reader settings"]')).toBeNull();
    expect(activeTransientSurfaceKind()).toBeNull();
  });

  it("lets the font picker own the first Escape before Reader Settings", async () => {
    const host = createContainer();
    const onClose = vi.fn();
    await act(async () => root?.render(<ControlledPanel onClose={onClose} />));
    const typeface = host.querySelector<HTMLButtonElement>(
      'button[aria-label^="Reader typeface:"]',
    )!;

    await act(async () => typeface.click());
    expect(activeTransientSurfaceKind()).toBe("popover");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { cancelable: true, key: "Escape" }));
    });

    expect(typeface.getAttribute("aria-expanded")).toBe("false");
    expect(host.querySelector('aside[aria-label="Reader settings"]')).not.toBeNull();
    expect(activeTransientSurfaceKind()).toBe("reader-panel");
    expect(onClose).not.toHaveBeenCalled();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { cancelable: true, key: "Escape" }));
    });

    expect(onClose).toHaveBeenCalledOnce();
    expect(host.querySelector('aside[aria-label="Reader settings"]')).toBeNull();
    expect(activeTransientSurfaceKind()).toBeNull();
  });

  it("remains registered beneath a modal and closes after the modal is dismissed", async () => {
    const host = createContainer();
    const onPanelClose = vi.fn();
    const onModalClose = vi.fn();
    await act(async () =>
      root?.render(<PanelWithModal onModalClose={onModalClose} onPanelClose={onPanelClose} />),
    );

    const openModal = Array.from(host.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent === "Open modal",
    )!;
    await act(async () => openModal.click());

    expect(activeTransientSurfaceKind()).toBe("app-dialog");
    expect(host.querySelector('aside[aria-label="Reader settings"]')).not.toBeNull();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { cancelable: true, key: "Escape" }));
    });

    expect(onModalClose).toHaveBeenCalledOnce();
    expect(onPanelClose).not.toHaveBeenCalled();
    expect(activeTransientSurfaceKind()).toBe("reader-panel");
    expect(host.querySelector('aside[aria-label="Reader settings"]')).not.toBeNull();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { cancelable: true, key: "Escape" }));
    });

    expect(onPanelClose).toHaveBeenCalledOnce();
    expect(activeTransientSurfaceKind()).toBeNull();
  });

  it("uses the same resolver scope contract as the other reader panels", async () => {
    await renderPanel();
    const epubDocument = document.implementation.createHTMLDocument("EPUB");
    const target = epubDocument.createElement("p");
    epubDocument.body.append(target);
    const interactionContext = {
      applicationDocument: document,
      platform: "windows-linux" as const,
      sourceDocument: epubDocument,
    };

    expect(
      resolveKeyboardCommand(
        keyboardEvent(target),
        [command("reader.command", "reader")],
        keyboardPreferences,
        interactionContext,
      )?.command.id,
    ).toBe("reader.command");

    for (const scope of ["global", "library", "folders", "settings"] as const) {
      expect(
        resolveKeyboardCommand(
          keyboardEvent(target),
          [command(`${scope}.command`, scope)],
          keyboardPreferences,
          interactionContext,
        ),
      ).toBeNull();
    }
  });
});
