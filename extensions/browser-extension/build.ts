import { cpSync, existsSync, mkdirSync, rmSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';

const ROOT = resolve(import.meta.dir);
const DIST_DIR = join(ROOT, 'dist');
const ICONS_DIR = join(ROOT, 'icons');
const SHARED_BRAND_DIR = resolve(ROOT, '../../assets/brand');
const TARGETS = ['chrome', 'firefox'] as const;
const ICON_SIZES = [16, 48, 128] as const;

function resolveBrandIconPath(size: number): string {
  const localIcon = join(ICONS_DIR, `icon${size}.png`);
  if (existsSync(localIcon)) {
    return localIcon;
  }

  const sharedIcon = join(SHARED_BRAND_DIR, `ext-icon${size}.png`);
  if (existsSync(sharedIcon)) {
    return sharedIcon;
  }

  throw new Error(
    `Missing pre-rendered brand icon for ${size}x${size} at ${localIcon} or ${sharedIcon}`
  );
}

async function bundleEntry(entrypoint: string, outfile: string): Promise<void> {
  const result = await Bun.build({
    entrypoints: [entrypoint],
    outdir: dirname(outfile),
    naming: basename(outfile),
    target: 'browser',
    format: 'iife',
    minify: false,
    sourcemap: 'none',
  });

  if (!result.success) {
    const errors = result.logs.map((l) => l.message).join('\n');
    throw new Error(`Bun.build failed for ${entrypoint}:\n${errors}`);
  }
}

async function main(): Promise<void> {
  const start = performance.now();
  rmSync(DIST_DIR, { recursive: true, force: true });

  const iconPaths = new Map<number, string>();
  for (const size of ICON_SIZES) {
    iconPaths.set(size, resolveBrandIconPath(size));
  }

  for (const target of TARGETS) {
    const targetDir = join(DIST_DIR, target);
    const bgDir = join(targetDir, 'background');
    const contentDir = join(targetDir, 'content');
    const popupDir = join(targetDir, 'popup');
    const iconsDir = join(targetDir, 'icons');

    mkdirSync(bgDir, { recursive: true });
    mkdirSync(contentDir, { recursive: true });
    mkdirSync(popupDir, { recursive: true });
    mkdirSync(iconsDir, { recursive: true });

    await bundleEntry(
      join(ROOT, 'src/background/service_worker.ts'),
      join(bgDir, 'service_worker.js')
    );
    await bundleEntry(
      join(ROOT, 'src/content/page_hook.ts'),
      join(contentDir, 'page_hook.js')
    );
    await bundleEntry(
      join(ROOT, 'src/content/video_panel.ts'),
      join(contentDir, 'video_panel.js')
    );
    await bundleEntry(
      join(ROOT, 'src/popup/popup.ts'),
      join(popupDir, 'popup.js')
    );

    cpSync(join(ROOT, 'src/popup/popup.html'), join(popupDir, 'popup.html'));
    cpSync(join(ROOT, 'src/popup/popup.css'), join(popupDir, 'popup.css'));
    cpSync(join(ROOT, `manifests/${target}.json`), join(targetDir, 'manifest.json'));

    for (const size of ICON_SIZES) {
      cpSync(iconPaths.get(size)!, join(iconsDir, `icon${size}.png`));
    }
  }

  const elapsed = Math.round(performance.now() - start);
  console.log(`Built Chrome and Firefox extensions in dist/chrome and dist/firefox (${elapsed}ms).`);
}

await main();
