// Draws the logo and makes every icon from it.
//
//     node brand/make.mjs          (needs Playwright with Chromium)
//
// The drawing: a small M inside a large one. Mail and Mux, many mailboxes in
// one.
import { createRequire } from 'node:module';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const OUTER = 'M112 372 V188 Q112 140 148 172 L238 252 Q256 268 274 252 L364 172 Q400 140 400 188 V372';
const INNER = 'M184 372 V300 Q184 276 202 292 L240 324 Q256 338 272 324 L310 292 Q328 276 328 300 V372';
const [FROM, TO] = ['#37913D', '#14532D'];

const write = (path, data) => {
  mkdirSync(dirname(resolve(root, path)), { recursive: true });
  writeFileSync(resolve(root, path), data);
};
const mark = (outer, inner, scale = 1) =>
  `<g fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="42"${scale === 1 ? '' : ` transform="translate(256 256) scale(${scale}) translate(-256 -256)"`}><path d="${OUTER}" stroke="${outer}"/><path d="${INNER}" stroke="${inner}"/></g>`;
const svg = (body, radius, box = '0 0 512 512') =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${box}">${radius === undefined ? '' : `<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${FROM}"/><stop offset="1" stop-color="${TO}"/></linearGradient></defs><rect width="512" height="512" rx="${radius}" fill="url(#g)"/>`}${body}</svg>\n`;

const logo = svg(mark('#fff', '#A5D6A7'), 132);
// Cut into a shape by the system: the drawing stays inside the middle.
const full = svg(mark('#fff', '#A5D6A7', 0.78), 0);
write('brand/logo.svg', logo);
write('brand/mark.svg', svg(mark('#1B5E20', '#66A86A'), undefined, '80 128 352 276'));

const res = 'app/android/app/src/main/res';
const xml = '<?xml version="1.0" encoding="utf-8"?>\n';
const ns = 'xmlns:android="http://schemas.android.com/apk/res/android"';
const stroke = (d, color) => `        <path android:pathData="${d}"
            android:strokeColor="${color}" android:strokeWidth="42"
            android:strokeLineCap="round" android:strokeLineJoin="round" />\n`;
const vector = (outer, inner) => `${xml}<vector ${ns}
    android:width="108dp" android:height="108dp"
    android:viewportWidth="512" android:viewportHeight="512">
    <group android:pivotX="256" android:pivotY="256" android:scaleX="0.62" android:scaleY="0.62">
${stroke(OUTER, outer)}${stroke(INNER, inner)}    </group>
</vector>\n`;
write(`${res}/drawable/ic_launcher_foreground.xml`, vector('#FFFFFF', '#A5D6A7'));
write(`${res}/drawable/ic_launcher_monochrome.xml`, vector('#FFFFFF', '#99FFFFFF'));
// Android draws it in one colour, small, next to a notification.
write(`${res}/drawable/ic_notification.xml`, `${xml}<vector ${ns}
    android:width="24dp" android:height="24dp"
    android:viewportWidth="400" android:viewportHeight="400">
    <group android:translateX="-56" android:translateY="-66">
${stroke(OUTER, '#FFFFFF')}${stroke(INNER, '#FFFFFF')}    </group>
</vector>\n`);
// Named only from Dart, where the build does not look.
write(`${res}/raw/keep.xml`, `${xml}<resources xmlns:tools="http://schemas.android.com/tools" tools:keep="@drawable/ic_notification" />\n`);
write(`${res}/drawable/ic_launcher_background.xml`, `${xml}<shape ${ns}>
    <gradient android:type="linear" android:angle="315" android:startColor="${FROM}" android:endColor="${TO}" />
</shape>\n`);
write(`${res}/mipmap-anydpi-v26/ic_launcher.xml`, `${xml}<adaptive-icon ${ns}>
    <background android:drawable="@drawable/ic_launcher_background" />
    <foreground android:drawable="@drawable/ic_launcher_foreground" />
    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />
</adaptive-icon>\n`);

const browser = await chromium.launch();
const page = await browser.newPage();
const png = async (source, size) => {
  await page.setViewportSize({ width: size, height: size });
  await page.setContent(`<body style="margin:0">${source.replace('<svg ', `<svg style="display:block" width="${size}" height="${size}" `)}`);
  return page.screenshot({ omitBackground: true });
};
write('app/web/favicon.png', await png(logo, 32));
for (const n of [192, 512]) {
  write(`app/web/icons/Icon-${n}.png`, await png(logo, n));
  write(`app/web/icons/Icon-maskable-${n}.png`, await png(full, n));
}
for (const [name, n] of [['mdpi', 48], ['hdpi', 72], ['xhdpi', 96], ['xxhdpi', 144], ['xxxhdpi', 192]]) {
  write(`${res}/mipmap-${name}/ic_launcher.png`, await png(logo, n));
}
write('app/linux/packaging/io.github.lucacraft89.mailmux.png', await png(logo, 512));

// An .ico is a list of PNG files.
const sizes = [16, 24, 32, 48, 64, 128, 256];
const images = [];
for (const n of sizes) images.push(await png(logo, n));
const head = Buffer.alloc(6 + 16 * sizes.length);
head.writeUInt16LE(1, 2);
head.writeUInt16LE(sizes.length, 4);
let at = head.length;
sizes.forEach((n, i) => {
  const e = 6 + 16 * i;
  head.writeUInt8(n % 256, e);
  head.writeUInt8(n % 256, e + 1);
  head.writeUInt16LE(1, e + 4);
  head.writeUInt16LE(32, e + 6);
  head.writeUInt32LE(images[i].length, e + 8);
  head.writeUInt32LE(at, e + 12);
  at += images[i].length;
});
write('app/windows/runner/resources/app_icon.ico', Buffer.concat([head, ...images]));
await browser.close();
