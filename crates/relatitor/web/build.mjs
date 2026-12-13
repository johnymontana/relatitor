// Builds the graph surface page into dist/: index.html and nvl-bundle.js.
// crates/relatitor/build.rs embeds both files in the app (macOS and Windows).
//
//   npm ci && npm run build
//
// Written as a Node script rather than shell commands so that it runs the same
// way on macOS, Windows and Linux.
import { build } from 'esbuild'
import { copyFileSync, mkdirSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const dist = join(here, 'dist')
mkdirSync(dist, { recursive: true })

await build({
  entryPoints: [join(here, 'src', 'main.js')],
  outfile: join(dist, 'nvl-bundle.js'),
  bundle: true,
  format: 'iife',
  platform: 'browser',
  target: ['es2020', 'safari15'],
  minify: true,
  // No source map: the app serves only index.html and the bundle.
  sourcemap: false,
  logLevel: 'info',
})
copyFileSync(join(here, 'src', 'index.html'), join(dist, 'index.html'))
console.log('wrote dist/index.html and dist/nvl-bundle.js')
