// The web UI's third-party notices: every package the build put in it, by name and version, with its
// licence, written to `third-party-notices.txt` next to `index.html` (so the appliance serves it at
// /third-party-notices.txt, and the image carries it with the rest of the web UI). Made from what
// the build actually bundled, so a dependency added or dropped changes it by itself. A package with
// no licence file of its own needs the file whose header says its licence in HEADER below, or the build
// fails. A package whose
// content the build takes in another way than by importing its files is named by `also`, as
// Tabler Icons is, whose shapes web/tabler.ts reads and hands on.
import fs from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'
import type { Plugin } from 'vite'

const NOTICES_FILE = 'third-party-notices.txt'

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`

/**
 * For a package that ships no licence file, its file whose leading comment says its copyright and
 * licence. That comment is its notice, with the MIT licence's text where it names that licence.
 */
const HEADER: Record<string, string> = {
  'qrcode-generator': 'dist/qrcode.js',
}

/** The leading `//` comment of a package's file, as plain lines, with the MIT licence's text after it where it names that licence. */
function header(file: string): string | undefined {
  const lines: string[] = []
  for (const line of fs.readFileSync(file, 'utf8').split('\n')) {
    if (!line.startsWith('//')) break
    lines.push(line.replace(/^\/\/ ?/, ''))
  }
  const text = lines.join('\n').trim()
  if (!/copyright/i.test(text)) return undefined
  return /MIT license/i.test(text) ? `${text}\n\n${MIT}` : text
}

export function notices(also: string[] = []): Plugin {
  const require = createRequire(import.meta.url)
  return {
    name: 'wrenway-notices',
    apply: 'build',
    generateBundle(_, bundle) {
      const roots = new Set<string>(also.map((name) => path.dirname(require.resolve(`${name}/package.json`))))
      for (const output of Object.values(bundle)) {
        if (output.type !== 'chunk') continue
        for (const id of output.moduleIds) {
          const root = packageRoot(id)
          if (root) roots.add(root)
        }
      }
      const parts = [...roots]
        .map((root) => {
          const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8')) as { name: string; version: string; license?: string }
          const file = fs.readdirSync(root).find((name) => /^(licen[cs]e|copying)(\.|$)/i.test(name))
          const text = file ? fs.readFileSync(path.join(root, file), 'utf8').trim() : HEADER[pkg.name] && header(path.join(root, HEADER[pkg.name]))
          if (!text) this.error(`${pkg.name} has no licence file: name the file whose header says its licence in HEADER in web/notices.ts`)
          return { name: pkg.name, text: `${pkg.name} ${pkg.version} (${pkg.license ?? 'see below'})\n\n${text}` }
        })
        .sort((a, b) => a.name.localeCompare(b.name))
      const heading = 'Third-party software in the Wrenway web UI, and its licences.'
      this.emitFile({ type: 'asset', fileName: NOTICES_FILE, source: [heading, ...parts.map((p) => p.text)].join(`\n\n${'-'.repeat(72)}\n\n`) + '\n' })
    },
  }
}

/** The directory of the package a bundled module comes from, or `undefined` for the web UI's own. */
function packageRoot(id: string): string | undefined {
  const file = id.replace(/^\0/, '').split('?')[0]
  const at = file.lastIndexOf('/node_modules/')
  if (at < 0) return undefined
  const rest = file.slice(at + '/node_modules/'.length).split('/')
  const name = rest[0].startsWith('@') ? rest.slice(0, 2) : rest.slice(0, 1)
  return path.join(file.slice(0, at), 'node_modules', ...name)
}
