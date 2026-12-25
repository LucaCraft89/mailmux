// npm run colors: writes colors.css, the colours of the default seed.
import { build } from 'esbuild'
import { mkdtemp, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const here = import.meta.dirname
const outfile = join(await mkdtemp(join(tmpdir(), 'colors-')), 'scheme.mjs')
await build({ entryPoints: [join(here, 'scheme.ts')], bundle: true, format: 'esm', outfile })
const { schemeCss, DEFAULT_SEED } = await import(outfile)
await writeFile(join(here, 'colors.css'), `/* Made by npm run colors. */\n${schemeCss(DEFAULT_SEED)}`)
