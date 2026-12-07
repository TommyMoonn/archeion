// Regenerates the native icon assets in crates/ui/assets/icons from the
// pinned upstream commits recorded in icons.json. Each role is stored under
// its semantic name so application code never depends on upstream file names
// (AST-002). A null mapping marks a reviewed Lucide fallback and has no file.
//
// Usage: node scripts/sync-native-icons.mjs
// The application never runs this; it loads only the committed files (DEP-017).

import { mkdir, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const iconsDirectory = path.join(root, 'crates', 'ui', 'assets', 'icons');
const manifest = JSON.parse(await readFile(path.join(iconsDirectory, 'icons.json'), 'utf8'));

async function fetchText(repository, commit, file) {
  const url = `https://raw.githubusercontent.com/${repository}/${commit}/${file}`;
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`${url}: HTTP ${response.status}`);
  }
  return response.text();
}

for (const [family, source] of Object.entries(manifest.families)) {
  if (!/^[0-9a-f]{40}$/.test(source.commit)) {
    throw new Error(`${family}: pin a full commit, not ${source.commit}`);
  }
  // Download into a staging directory so a failed sync leaves the committed
  // family intact.
  const directory = path.join(iconsDirectory, family);
  const staging = `${directory}.sync`;
  await rm(staging, { recursive: true, force: true });
  await mkdir(staging, { recursive: true });
  await writeFile(
    path.join(staging, 'LICENSE'),
    await fetchText(source.repository, source.commit, 'LICENSE'),
  );
  for (const [role, glyphs] of Object.entries(manifest.roles)) {
    const glyph = glyphs[family];
    if (glyph === null) {
      continue;
    }
    if (typeof glyph !== 'string' || !/^[a-z0-9-]+$/.test(glyph)) {
      throw new Error(`${family}/${role}: invalid glyph ${JSON.stringify(glyph)}`);
    }
    const svg = await fetchText(source.repository, source.commit, `${source.directory}/${glyph}.svg`);
    await writeFile(path.join(staging, `${role}.svg`), svg);
  }
  await rm(directory, { recursive: true, force: true });
  await rename(staging, directory);
  const count = (await readdir(directory)).filter((file) => file.endsWith('.svg')).length;
  console.log(`${family}: ${count} glyphs from ${source.repository}@${source.release}`);
}
