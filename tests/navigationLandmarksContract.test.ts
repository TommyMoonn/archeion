import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

function read(relativePath: string): string {
  return readFileSync(resolve(process.cwd(), relativePath), "utf8");
}

describe("navigation landmarks", () => {
  it("names collection and Settings search and navigation landmarks", () => {
    const librarySidebar = read("src/features/library/LibrarySidebar.tsx");
    const series = read("src/features/series/SeriesOverviewHeader.tsx");
    const settings = read("src/features/settings/SettingsSidebar.tsx");
    const settingsLayout = read("src/features/settings/SettingsWindowLayout.tsx");

    expect(librarySidebar).toContain('aria-label="Library navigation"');
    expect(series).toContain('aria-label="Series search"');
    expect(series).toContain('role="search"');
    expect(settingsLayout).toContain('aria-label="Settings navigation"');
    expect(settings).toContain('aria-label="Settings search"');
    expect(settings).toContain('aria-label="Settings sections"');
  });

  it("keeps the shared Settings surface free of a competing main landmark", () => {
    const settings = read("src/features/settings/SettingsSurface.tsx");
    const settingsLayout = read("src/features/settings/SettingsWindowLayout.tsx");

    expect(settingsLayout).toMatch(/<section\s+aria-label="Settings content"/);
    expect(settingsLayout).not.toContain("<main");
    expect(settings).not.toContain('<main className="settings-content"');
  });
});
