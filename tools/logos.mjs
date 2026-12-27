// Makes service/assets/logos.png and logos.txt from the drawings in tools/logos/, for the header of the TV.
// Only when a drawing changes: node tools/logos.mjs [CHROME]
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const here = import.meta.dirname;
const chrome = process.argv[2] ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
/** Twice what the biggest screen needs. */
const BOX = { width: 640, height: 128 };

// `keep` says which part of the drawing are the letters: what is there at all ("ink"), what is light, or what is not white.
// `crop` is the part of the drawing to take, and `without` the ones to leave out, from 0 to 1: left, top, right, bottom.
// `bigger` is for letters that are small in their drawing: how many times the space of the rest it takes.
const logos = readFileSync(join(here, 'logos/logos.tsv'), 'utf8').split('\n').filter((line) => line && !line.startsWith('#'))
  .map((line) => line.split('\t')).map(([system, file, keep, crop, without, bigger]) => ({
    system, keep, bigger: bigger || '1', crop: crop ? crop.split(',').map(Number) : [0, 0, 1, 1],
    without: (without ?? '').split(' ').filter(Boolean).map((one) => one.split(',').map(Number)),
    svg: `data:image/svg+xml;base64,${readFileSync(join(here, 'logos', file)).toString('base64')}`,
  }));

async function draw(logos, BOX) {
  const parts = [];
  for (const { system, keep, crop, without, bigger, svg } of logos) {
    const image = new Image();
    image.src = svg;
    await image.decode();
    const [wide, high] = [1600, Math.round((1600 * image.naturalHeight) / image.naturalWidth)];
    const canvas = new OffscreenCanvas(wide, high), context = canvas.getContext('2d', { willReadFrequently: true });
    context.drawImage(image, 0, 0, wide, high);
    for (const [l, t, r, b] of without) context.clearRect(l * wide, t * high, (r - l) * wide, (b - t) * high);
    const [x, y] = [Math.round(crop[0] * wide), Math.round(crop[1] * high)];
    const [w, h] = [Math.round(crop[2] * wide) - x, Math.round(crop[3] * high) - y];
    const { data } = context.getImageData(x, y, w, h);
    const cover = new Uint8ClampedArray(w * h);
    for (let i = 0; i < cover.length; i++) {
      const [r, g, b, a] = data.subarray(i * 4, i * 4 + 4);
      const light = keep === 'light' ? Math.max(r, g, b) : keep === 'white' ? Math.min(r, g, b) : keep === 'dark' ? 255 - Math.min(r, g, b) : 255;
      cover[i] = (light * a) / 255;
    }
    const most = cover.reduce((a, b) => Math.max(a, b), 1);
    const box = [w, h, 0, 0];
    for (let i = 0; i < cover.length; i++) {
      cover[i] = (cover[i] * 255) / most;
      if (cover[i] < 24) continue;
      const [cx, cy] = [i % w, Math.floor(i / w)];
      box[0] = Math.min(box[0], cx); box[1] = Math.min(box[1], cy); box[2] = Math.max(box[2], cx + 1); box[3] = Math.max(box[3], cy + 1);
    }
    const mask = new OffscreenCanvas(w, h), pen = mask.getContext('2d');
    const pixels = pen.createImageData(w, h);
    cover.forEach((c, i) => pixels.data.set([c, c, c, 255], i * 4));
    pen.putImageData(pixels, 0, 0);
    const [fromW, fromH] = [box[2] - box[0], box[3] - box[1]];
    const scale = Math.min(BOX.width / fromW, BOX.height / fromH, 1);
    parts.push({ system, bigger, mask, from: [box[0], box[1], fromW, fromH], w: Math.round(fromW * scale), h: Math.round(fromH * scale) });
  }
  const sheet = new OffscreenCanvas(Math.max(...parts.map((part) => part.w)), parts.reduce((sum, part) => sum + part.h, 0));
  const pen = sheet.getContext('2d');
  pen.fillRect(0, 0, sheet.width, sheet.height);
  pen.imageSmoothingQuality = 'high';
  let top = 0;
  const lines = parts.map(({ system, bigger, mask, from, w, h }) => {
    pen.drawImage(mask, ...from, 0, top, w, h);
    top += h;
    return `${system} ${w} ${h} ${top - h} ${bigger}`;
  });
  const { data } = pen.getImageData(0, 0, sheet.width, sheet.height);
  const rows = [];
  for (let y = 0; y < sheet.height; y++) {
    rows.push(0);
    for (let x = 0; x < sheet.width; x++) rows.push(data[(y * sheet.width + x) * 4]);
  }
  const packed = await new Response(new Blob([new Uint8Array(rows)]).stream().pipeThrough(new CompressionStream('deflate'))).arrayBuffer();
  return { width: sheet.width, height: sheet.height, lines, packed: btoa(Array.from(new Uint8Array(packed), (b) => String.fromCharCode(b)).join('')) };
}

const folder = mkdtempSync(join(tmpdir(), 'mistry-logos-'));
const page = join(folder, 'page.html');
writeFileSync(page, `<pre></pre><script>(${draw})(${JSON.stringify(logos)}, ${JSON.stringify(BOX)}).then((it) => { document.querySelector('pre').textContent = JSON.stringify(it); }, (e) => { document.querySelector('pre').textContent = String(e); });</script>`);
const html = execFileSync(chrome, ['--headless=new', '--allow-file-access-from-files', '--virtual-time-budget=60000', `--user-data-dir=${folder}/profile`, '--dump-dom', `file://${page}`], { maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] }).toString();
rmSync(folder, { recursive: true, force: true });
const { width, height, lines, packed } = JSON.parse(/<pre>(.*?)<\/pre>/s.exec(html)[1]);

const { crc32 } = await import('node:zlib');
const chunk = (name, data) => {
  const body = Buffer.concat([Buffer.from(name), data]), out = Buffer.alloc(body.length + 8);
  out.writeUInt32BE(data.length, 0);
  body.copy(out, 4);
  out.writeUInt32BE(crc32(body), body.length + 4);
  return out;
};
const head = Buffer.alloc(13);
head.writeUInt32BE(width, 0);
head.writeUInt32BE(height, 4);
head[8] = 8; // bits, of grey
writeFileSync(join(here, '../service/assets/logos.png'), Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', head), chunk('IDAT', Buffer.from(packed, 'base64')), chunk('IEND', Buffer.alloc(0))]));
writeFileSync(join(here, '../service/assets/logos.txt'), lines.join('\n') + '\n');
console.log(lines.join('\n'));
