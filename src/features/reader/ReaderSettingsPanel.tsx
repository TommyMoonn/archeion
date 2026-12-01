import { statusLinkClass } from "../../components/statusStyles";
import { Minus, Plus } from "lucide-react";
import { type ReactNode, useEffect, useId, useRef } from "react";

import { ReaderFontPicker } from "./ReaderFontPicker";
import { useInstalledFontFamilies } from "../../storage/useInstalledFontFamilies";
import type { InstalledFontCatalog } from "../../storage/installedFontCatalog";
import { IconButton } from "../../components/IconButton";
import { SegmentedControl } from "../../components/SegmentedControl";
import {
  readerReadingWidthOptions,
  type ReaderProgressPlacement,
  type ReaderSettings,
  type ReaderPresentation,
} from "../../types/reader";
import type { ReaderThemeSelection } from "../../types/settings";
import type { ThemeCatalogEntry } from "../../themes/themeCatalogReadModel";
import { ReaderThemeSelect } from "../themes/ReaderThemeSelect";
import { ReaderSidePanel } from "./ReaderSidePanel";
import type { ReaderPublicationLayoutCapability } from "./readerSession";
import { readerControlCapabilities } from "./readerSettingsCapabilities";
import { readerAppearanceControlClass } from "./readerPresentationStyles";
import { useReaderPanelFocus } from "./useReaderPanelFocus";

type ReaderSettingsPanelProps = {
  fontCatalog?: InstalledFontCatalog;
  layoutCapability: ReaderPublicationLayoutCapability | null;
  onClose: () => void;
  onReaderThemeCommit: (selection: ReaderThemeSelection) => void;
  onReaderThemeOpen: () => void;
  onSettingsCommit: (settings: ReaderSettings) => void;
  persistenceFailed: boolean;
  readerThemeCatalogError: string | null;
  readerThemeEntries: readonly ThemeCatalogEntry[];
  readerThemeSelection: ReaderThemeSelection;
  settings: ReaderSettings;
  presentation: ReaderPresentation;
  presentationStatus: "idle" | "saving" | "failed";
  onPresentationCommit: (presentation: ReaderPresentation) => void;
  onPresentationRetry: () => void;
};

const lineHeights = [
  { label: "Tight", value: "1.4" },
  { label: "Normal", value: "1.6" },
  { label: "Relaxed", value: "1.8" },
  { label: "Airy", value: "2" },
];

const progressPlacements: Array<{
  label: string;
  value: ReaderProgressPlacement;
}> = [
  { label: "Top", value: "top" },
  { label: "Side", value: "side" },
];

const readerModes = [
  { label: "Paged", value: "paged" },
  { label: "Continuous", value: "continuous" },
] as const;

const settingCopyClass = "m-0 text-caption-size leading-reader-panel-copy text-reader-muted";
const capabilityNoteClass = `${settingCopyClass} border-0 border-b border-solid border-reader-line py-reader-settings-row`;
const settingErrorClass =
  "mx-auto mt-reader-float-inset mb-0 inline-flex w-fit max-w-full items-center justify-center gap-control-gap-compact rounded-pill border-standard border-solid border-reader-navigation-error-line bg-reader-settings-error px-reader-panel-leading py-menu-padding text-center text-caption-size leading-settings-status text-reader-danger wrap-anywhere";

const readerSegmentsClass = [
  "grid w-full border-reader-line bg-reader-segments",
  "reader-segment:min-h-field-standard reader-segment:text-reader-muted",
  "reader-segment:aria-checked:border-reader-line reader-segment:aria-checked:bg-reader-setting-selected reader-segment:aria-checked:text-reader-strong",
  "reader-segment:control-hover:not-active:bg-reader-surface reader-segment:control-hover:text-reader-strong",
  "reader-segment:control-active:bg-reader-setting-active reader-segment:control-active:text-reader-strong",
].join(" ");

const stepperButtonClass =
  "bg-reader-surface [&.icon-button]:text-reader-text [&.icon-button]:control-hover:text-reader-text";

function ReaderSetting({
  children,
  className = "",
  label,
}: {
  children: ReactNode;
  className?: string;
  label: string;
}) {
  const labelId = `reader-setting-label-${useId()}`;

  return (
    <div
      aria-labelledby={labelId}
      className={`grid gap-reader-panel-leading border-0 border-b border-solid border-reader-line py-reader-settings-row reader-settings-short:py-reader-panel-edge ${className}`}
      role="group"
    >
      <span
        className="text-caption-size font-semibold tracking-field-label text-reader-muted"
        id={labelId}
      >
        {label}
      </span>
      {children}
    </div>
  );
}

export function ReaderSettingsPanel({
  fontCatalog,
  layoutCapability,
  onClose,
  onReaderThemeCommit,
  onReaderThemeOpen,
  onSettingsCommit,
  persistenceFailed,
  readerThemeCatalogError,
  readerThemeEntries,
  readerThemeSelection,
  settings,
  presentation,
  presentationStatus,
  onPresentationCommit,
  onPresentationRetry,
}: ReaderSettingsPanelProps) {
  const panelRef = useRef<HTMLElement>(null);
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const capabilities = readerControlCapabilities(layoutCapability);
  const installedFonts = useInstalledFontFamilies(capabilities.contentAppearance, fontCatalog);
  const focusInitialTarget = useReaderPanelFocus();

  useEffect(() => {
    focusInitialTarget(closeButtonRef.current);
  }, [focusInitialTarget]);

  function update(changes: Partial<ReaderSettings>) {
    onSettingsCommit({ ...settings, ...changes });
  }

  return (
    <ReaderSidePanel
      accessibleLabel="Reader settings"
      className="@container/reader-settings reader-panel-icon:[&:not(:hover)]:control-active:bg-reader-chrome-active reader-panel-icon:[&:not(:hover)]:control-active:text-reader-strong"
      closeButtonRef={closeButtonRef}
      closeLabel="Close reader settings"
      eyebrow="Reading"
      id="reader-settings"
      onClose={onClose}
      ref={panelRef}
      title="Appearance"
    >
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-reader-panel-inset pb-reader-float-inset scrollbar-gutter-stable">
        {layoutCapability === "fixed-layout" ? (
          <p className={capabilityNoteClass}>
            This fixed-layout book keeps its publisher-designed pages. Typeface, text size, line
            spacing, page width, theme, and reading mode are unavailable.
          </p>
        ) : layoutCapability === null ? (
          <p className={capabilityNoteClass}>
            Book appearance controls will be available after the book opens.
          </p>
        ) : null}

        {capabilities.readingMode ? (
          <ReaderSetting label="Reading mode">
            <SegmentedControl
              className={readerSegmentsClass}
              label="Reader mode"
              onChange={(mode) => update({ mode })}
              options={[...readerModes]}
              size="standard"
              value={settings.mode}
            />
          </ReaderSetting>
        ) : null}

        {capabilities.readerTheme ? (
          <ReaderSetting label="Reader theme">
            <ReaderThemeSelect
              className={readerAppearanceControlClass}
              entries={readerThemeEntries}
              onChange={onReaderThemeCommit}
              onOpen={onReaderThemeOpen}
              selection={readerThemeSelection}
            />
          </ReaderSetting>
        ) : null}

        {capabilities.contentAppearance ? (
          <>
            <ReaderSetting label="Book layout">
              <SegmentedControl
                className={readerSegmentsClass}
                label="Book layout"
                onChange={onPresentationCommit}
                options={[
                  { label: "Archeion", value: "archeion" },
                  { label: "Publisher", value: "publisher" },
                ]}
                size="standard"
                value={presentation}
              />
              <span
                aria-live="polite"
                className={presentationStatus === "saving" ? settingCopyClass : "sr-only"}
                role={presentationStatus === "saving" ? "status" : undefined}
              >
                {presentationStatus === "saving" ? "Saving book layout…" : null}
              </span>
              {presentationStatus === "failed" ? (
                <div>
                  <p className={settingErrorClass} role="alert">
                    Book layout could not be saved. The saved layout has been restored.
                  </p>
                  <button
                    className={`${statusLinkClass} mt-status-link-gap`}
                    onClick={onPresentationRetry}
                    type="button"
                  >
                    Retry saving book layout
                  </button>
                </div>
              ) : null}
            </ReaderSetting>
            <ReaderSetting label="Typeface">
              <ReaderFontPicker
                ariaLabel="Reader typeface"
                catalogLoading={installedFonts.loading}
                className={`${readerAppearanceControlClass} reader-font-palette scheme-dark reader-light-palette:scheme-light`}
                id="reader-font-family"
                installedFamilies={installedFonts.families}
                onChange={(fontFamily) => update({ fontFamily })}
                selection={settings.fontFamily}
              />
            </ReaderSetting>

            <ReaderSetting
              className="grid-cols-reader-settings-inline items-center reader-settings-stacked:grid-cols-1 reader-settings-stacked:items-start"
              label="Text size"
            >
              <div className="grid grid-cols-reader-stepper items-center gap-reader-panel-gap reader-settings-stacked:justify-self-start">
                <IconButton
                  className={stepperButtonClass}
                  disabled={settings.fontSize <= 14}
                  label="Decrease text size"
                  onClick={() => update({ fontSize: Math.max(14, settings.fontSize - 1) })}
                  size="compact"
                >
                  <Minus aria-hidden="true" />
                </IconButton>
                <output
                  aria-live="polite"
                  className="text-center text-meta-only text-reader-strong tabular-nums"
                >
                  {settings.fontSize}px
                </output>
                <IconButton
                  className={stepperButtonClass}
                  disabled={settings.fontSize >= 28}
                  label="Increase text size"
                  onClick={() => update({ fontSize: Math.min(28, settings.fontSize + 1) })}
                  size="compact"
                >
                  <Plus aria-hidden="true" />
                </IconButton>
              </div>
            </ReaderSetting>

            <ReaderSetting label="Line spacing">
              <SegmentedControl
                className={readerSegmentsClass}
                label="Reader line spacing"
                onChange={(lineHeight) => update({ lineHeight: Number(lineHeight) })}
                options={lineHeights}
                size="standard"
                value={String(settings.lineHeight)}
              />
            </ReaderSetting>

            <ReaderSetting label="Page width">
              <SegmentedControl
                className={readerSegmentsClass}
                label="Reader page width"
                onChange={(readingWidth) => update({ readingWidth })}
                options={[...readerReadingWidthOptions]}
                size="standard"
                value={settings.readingWidth}
              />
            </ReaderSetting>
          </>
        ) : null}

        {capabilities.progressPlacement ? (
          <ReaderSetting label="Progress bar">
            <SegmentedControl
              className={readerSegmentsClass}
              label="Reader progress bar placement"
              onChange={(progressPlacement) => update({ progressPlacement })}
              options={progressPlacements}
              size="standard"
              value={settings.progressPlacement}
            />
          </ReaderSetting>
        ) : null}

        {persistenceFailed || readerThemeCatalogError ? (
          <p aria-live="polite" className={settingErrorClass} role="alert">
            {persistenceFailed ? "Settings could not be saved" : readerThemeCatalogError}
          </p>
        ) : null}
      </div>
    </ReaderSidePanel>
  );
}
