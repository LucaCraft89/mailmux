// Makes the banner of the README and the site from the logo and screenshots.
//
//     node brand/banner.mjs          (needs Playwright with Chromium)
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const data = (path, type) => `data:${type};base64,${readFileSync(resolve(root, path)).toString('base64')}`;
const font = (name) => data(`app/assets/fonts/Inter-${name}.otf`, 'font/otf');

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 640 }, deviceScaleFactor: 2 });
await page.setContent(`<!doctype html><style>
@font-face { font-family: Inter; src: url(${font('Regular')}); font-weight: 400 }
@font-face { font-family: Inter; src: url(${font('Bold')}); font-weight: 650 }
* { margin: 0; box-sizing: border-box }
body { width: 1280px; height: 640px; overflow: hidden; position: relative; color: #fff; font-family: Inter;
  background: linear-gradient(135deg, #2f8a36, #0e4022) }
.name { position: absolute; left: 72px; top: 76px; display: flex; align-items: center; gap: 18px; font-size: 40px; font-weight: 650; letter-spacing: -.02em }
.name img { width: 68px; border-radius: 18px; box-shadow: 0 0 0 2px rgb(255 255 255 / .25) }
h1 { position: absolute; left: 72px; top: 196px; font-size: 66px; line-height: 1.07; letter-spacing: -.035em; font-weight: 650 }
p { position: absolute; left: 72px; top: 444px; width: 430px; font-size: 22px; line-height: 1.45; text-wrap: balance; color: #d9f2d8 }
.shot { position: absolute; box-shadow: 0 18px 60px rgb(0 0 0 / .42) }
.wide { left: 640px; top: 72px; width: 860px; border-radius: 22px }
.tall { left: 548px; top: 184px; width: 190px; border-radius: 24px }
</style>
<div class="name"><img src="${data('brand/logo.svg', 'image/svg+xml')}">Mailmux</div>
<h1>Every mailbox.<br>One inbox.<br>Your server.</h1>
<p>Self-hosted mail client with native apps for Android, Linux and Windows, and the web.</p>
<img class="shot wide" src="${data('docs/public/shots/desktop-light.webp', 'image/webp')}">
<img class="shot tall" src="${data('docs/public/shots/phone-inbox-dark.webp', 'image/webp')}">`);
await page.evaluate(() => document.fonts.ready);
await page.waitForTimeout(500);
await page.screenshot({ path: resolve(root, 'docs/public/banner.png') });
await browser.close();
