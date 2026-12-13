import { cpSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { deflateSync } from 'node:zlib';

const ROOT = resolve(import.meta.dir);
const DIST_DIR = join(ROOT, 'dist');
const TARGETS = ['chrome', 'firefox'] as const;
const ICON_SIZES = [16, 48, 128] as const;

// --- Pure TypeScript PNG Icon Generator ---
const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) {
    crc = CRC_TABLE[(crc ^ bytes[i]!) & 0xff]! ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function makePngChunk(type: string, data: Uint8Array): Uint8Array {
  const chunk = new Uint8Array(4 + 4 + data.length + 4);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, data.length, false);
  for (let i = 0; i < 4; i++) {
    chunk[4 + i] = type.charCodeAt(i);
  }
  chunk.set(data, 8);
  const crc = crc32(chunk.subarray(4, 8 + data.length));
  view.setUint32(8 + data.length, crc, false);
  return chunk;
}

function clamp01(v: number): number {
  return v < 0 ? 0 : v > 1 ? 1 : v;
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = clamp01((x - edge0) / (edge1 - edge0));
  return t * t * (3 - 2 * t);
}

function renderDolphinIconPng(size: number): Uint8Array {
  const stride = 1 + size * 4;
  const raw = new Uint8Array(stride * size);
  const radius = size * 0.22;
  const half = size * 0.5;
  const innerHalf = half - radius;

  for (let y = 0; y < size; y++) {
    const rowOffset = y * stride;
    raw[rowOffset] = 0; // filter type None

    for (let x = 0; x < size; x++) {
      // Normalized coordinates in [-1, 1]
      const px = x + 0.5;
      const py = y + 0.5;

      // Rounded-square SDF for anti-aliased edges
      const qx = Math.abs(px - half) - innerHalf;
      const qy = Math.abs(py - half) - innerHalf;
      const outside = Math.hypot(Math.max(qx, 0), Math.max(qy, 0));
      const inside = Math.min(Math.max(qx, qy), 0);
      const sdf = outside + inside - radius;
      const bgAlpha = 1 - smoothstep(-0.85, 0.85, sdf);

      if (bgAlpha <= 0.001) {
        continue;
      }

      // Ocean blue (#0284c7) to bright cyan (#06b6d4) diagonal gradient
      const grad = clamp01((px / size) * 0.55 + (py / size) * 0.45);
      let r = 2 * (1 - grad) + 6 * grad;
      let g = 132 * (1 - grad) + 182 * grad;
      let b = 199 * (1 - grad) + 212 * grad;

      // Stylized dolphin fin + wave arc in normalized [0, 1] space
      const nx = px / size;
      const ny = py / size;

      // Subtle inner highlight ring near top-left
      const shine = clamp01(1 - Math.hypot(nx - 0.28, ny - 0.22) * 1.4) * 0.22;
      r = r * (1 - shine) + 255 * shine;
      g = g * (1 - shine) + 255 * shine;
      b = b * (1 - shine) + 255 * shine;

      // Curved dolphin body/fin silhouette via two overlapping crescent arcs + dorsal fin
      const dOuter = Math.hypot(nx - 0.56, ny - 0.58) - 0.28;
      const dCut = Math.hypot(nx - 0.62, ny - 0.72) - 0.25;
      const bodyMask =
        (1 - smoothstep(-0.025, 0.025, dOuter)) * smoothstep(-0.025, 0.025, dCut);

      // Dorsal fin triangle-ish curve
      const finCenterDist = Math.hypot((nx - 0.46) * 1.4, (ny - 0.34) * 1.1);
      const finCutDist = Math.hypot((nx - 0.55) * 1.3, (ny - 0.38) * 1.1);
      const finMask =
        ny < 0.5 && nx > 0.32 && nx < 0.62
          ? (1 - smoothstep(-0.025, 0.025, finCenterDist - 0.14)) *
            smoothstep(-0.025, 0.025, finCutDist - 0.09)
          : 0;

      // Sleek download chevron / wave accent below
      const waveDist = Math.abs(ny - (0.74 - 0.04 * Math.sin(nx * Math.PI * 2))) - 0.032;
      const waveMask =
        nx > 0.24 && nx < 0.76 ? 1 - smoothstep(-0.015, 0.015, waveDist) : 0;

      const fgMask = clamp01(Math.max(bodyMask, finMask, waveMask * 0.9));

      r = r * (1 - fgMask) + 255 * fgMask;
      g = g * (1 - fgMask) + 255 * fgMask;
      b = b * (1 - fgMask) + 255 * fgMask;

      const pixelIdx = rowOffset + 1 + x * 4;
      raw[pixelIdx] = Math.round(r);
      raw[pixelIdx + 1] = Math.round(g);
      raw[pixelIdx + 2] = Math.round(b);
      raw[pixelIdx + 3] = Math.round(bgAlpha * 255);
    }
  }

  const ihdr = new Uint8Array(13);
  const ihdrView = new DataView(ihdr.buffer);
  ihdrView.setUint32(0, size, false);
  ihdrView.setUint32(4, size, false);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0; // compression
  ihdr[11] = 0; // filter
  ihdr[12] = 0; // interlace

  const compressed = deflateSync(raw, { level: 9 });
  const signature = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdrChunk = makePngChunk('IHDR', ihdr);
  const idatChunk = makePngChunk('IDAT', compressed);
  const iendChunk = makePngChunk('IEND', new Uint8Array(0));

  const out = new Uint8Array(
    signature.length + ihdrChunk.length + idatChunk.length + iendChunk.length
  );
  let offset = 0;
  for (const part of [signature, ihdrChunk, idatChunk, iendChunk]) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

async function bundleEntry(entrypoint: string, outfile: string): Promise<void> {
  const result = await Bun.build({
    entrypoints: [entrypoint],
    outdir: resolve(outfile, '..'),
    naming: outfile.split('/').pop(),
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

  const iconBuffers = new Map<number, Uint8Array>();
  for (const size of ICON_SIZES) {
    iconBuffers.set(size, renderDolphinIconPng(size));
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
      writeFileSync(join(iconsDir, `icon${size}.png`), iconBuffers.get(size)!);
    }
  }

  const elapsed = Math.round(performance.now() - start);
  console.log(`Built Chrome and Firefox extensions in dist/chrome and dist/firefox (${elapsed}ms).`);
}

await main();
