import puppeteer from 'puppeteer-core';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DIR = path.dirname(fileURLToPath(import.meta.url));
const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const DUR = 20, FPS = 60;

const probe = process.argv.includes('--probe');
const out = path.join(DIR, probe ? 'probe' : 'frames');
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });

const browser = await puppeteer.launch({
  executablePath: EDGE,
  headless: 'new',
  args: ['--force-device-scale-factor=1', '--hide-scrollbars', '--disable-lcd-text',
         '--allow-file-access-from-files', '--font-render-hinting=none'],
});
const page = await browser.newPage();
await page.setViewport({ width: 1920, height: 1080, deviceScaleFactor: 1 });
await page.goto('file:///' + path.join(DIR, 'scene.html').replace(/\\/g, '/'), { waitUntil: 'load' });
await page.waitForFunction('window.READY === true', { timeout: 30000 });

const times = probe
  ? [1.6, 2.6, 3.6, 5.0, 6.3, 7.2, 8.0, 9.0, 10.2, 11.0, 12.1, 12.9, 14.8, 15.5, 16.7, 17.1, 18.4, 19.4]
  : Array.from({ length: DUR * FPS }, (_, i) => i / FPS);

const t0 = Date.now();
for (let i = 0; i < times.length; i++) {
  await page.evaluate(t => window.seek(t), times[i]);
  const name = probe
    ? `t${times[i].toFixed(2)}.png`
    : `f${String(i).padStart(5, '0')}.png`;
  await page.screenshot({ path: path.join(out, name), type: 'png', optimizeForSpeed: true });
  if (!probe && i % 120 === 0) {
    const el = (Date.now() - t0) / 1000;
    process.stdout.write(`  ${i}/${times.length}  ${el.toFixed(0)}s  (eta ${(el / (i || 1) * (times.length - i)).toFixed(0)}s)\n`);
  }
}
await browser.close();
console.log(`done: ${times.length} frames in ${((Date.now() - t0) / 1000).toFixed(0)}s -> ${out}`);
