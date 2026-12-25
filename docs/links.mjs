// VitePress looks for missing pages; this looks for missing sections of them.
import { globSync, readFileSync } from 'node:fs';
import { join, posix } from 'node:path';

const dist = join(import.meta.dirname, '.vitepress/dist');
const pages = new Map(globSync('**/*.html', { cwd: dist }).map((p) => [p, readFileSync(join(dist, p), 'utf8')]));
const ids = new Map([...pages].map(([p, html]) => [p, new Set([...html.matchAll(/ id="([^"]+)"/g)].map((m) => m[1]))]));
let bad = 0;
for (const [page, html] of pages) {
  for (const [, link] of html.matchAll(/<a[^>]* href="([^":]*#[^"]+)"/g)) {
    const [path, id] = link.split('#');
    let target = page;
    if (path) {
      target = path.startsWith('/mailmux/') ? path.slice(9) : posix.join(posix.dirname(page), path);
      target = target === '' || target === './' ? 'index.html' : target.endsWith('/') ? `${target}index.html` : `${target}.html`;
    }
    if (ids.get(target)?.has(id)) continue;
    console.error(`${page}: ${link}`);
    bad++;
  }
}
console.log(bad ? `${bad} links go nowhere` : `Links in ${pages.size} pages are fine`);
process.exit(bad ? 1 : 0);
