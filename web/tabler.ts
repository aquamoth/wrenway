// Tabler Icons' outline set (the @tabler/icons package, MIT), bundled with the web UI so the
// appliance never fetches an icon from the internet (#223). The pack's shapes are 1 MB, so this Vite
// plugin cuts them up into virtual modules, which the build turns into chunks of their own:
//
// - `virtual:tabler/drawn`: the shapes of the icons the web UI draws by default and offers first
//   (src/icons/bundled.ts), in the main bundle, so they draw at once; and a loader for each chunk.
// - `virtual:tabler/bucket/<n>`: every other icon's shape, in BUCKETS chunks (src/icons/bucket.ts),
//   loaded when an icon in one of them is to be drawn (src/icons/shapes.ts).
// - `virtual:tabler/catalog`: every icon's name with its tags and category, which the picker searches
//   (src/icons/IconPicker.tsx), loaded only when the picker opens.
//
// A shape is a list of paths: a path's `d` alone, or its attributes where it has more.
import fs from 'node:fs'
import { createRequire } from 'node:module'
import type { Plugin } from 'vite'
import { BUCKETS, bucketOf } from './src/icons/bucket.ts'
import { BUNDLED } from './src/icons/bundled.ts'

const DRAWN = 'virtual:tabler/drawn'
const BUCKET = 'virtual:tabler/bucket/'
const CATALOG = 'virtual:tabler/catalog'
// What each resolves to: the build names a chunk after its module's name (tabler-shapes-7.js).
const SHAPES = '\0tabler-shapes-'
const SEARCHED = '\0tabler-catalog'

type Path = string | Record<string, string>
type Pack = { shapes: Map<string, Path[]>; catalog: [string, string][] }

export function tabler(): Plugin {
  let pack: Pack | undefined
  const read = () => (pack ??= readPack())
  return {
    name: 'wrenway-tabler',
    resolveId(id) {
      if (id === DRAWN) return `\0${id}`
      if (id === CATALOG) return SEARCHED
      if (id.startsWith(BUCKET)) return SHAPES + id.slice(BUCKET.length)
      return undefined
    },
    load(id) {
      if (id === `\0${DRAWN}`) {
        const { shapes } = read()
        const missing = BUNDLED.filter((icon) => !shapes.has(icon))
        if (missing.length) this.error(`Tabler Icons has no outline icon ${missing.join(', ')} (src/icons/bundled.ts)`)
        const bundled = Object.fromEntries(BUNDLED.map((icon) => [icon, shapes.get(icon)]))
        const loaders = Array.from({ length: BUCKETS }, (_, n) => `() => import(${JSON.stringify(BUCKET + n)}).then((m) => m.default)`)
        return [
          `export const bundled = ${JSON.stringify(bundled)}`,
          `export const buckets = [${loaders.join(', ')}]`,
          `export const catalog = () => import(${JSON.stringify(CATALOG)}).then((m) => m.default)`,
        ].join('\n')
      }
      if (id === SEARCHED) return `export default ${JSON.stringify(read().catalog)}`
      if (id.startsWith(SHAPES)) {
        const n = Number(id.slice(SHAPES.length))
        return `export default ${JSON.stringify(Object.fromEntries([...read().shapes].filter(([icon]) => bucketOf(icon) === n)))}`
      }
      return undefined
    },
  }
}

/** The pack's outline icons as the virtual modules hand them on, from the installed package. */
function readPack(): Pack {
  const require = createRequire(import.meta.url)
  const json = (file: string) => JSON.parse(fs.readFileSync(require.resolve(`@tabler/icons/${file}`), 'utf8'))
  const nodes: Record<string, [string, Record<string, string>][]> = json('tabler-nodes-outline.json')
  const icons: Record<string, { name: string; tags?: (string | number)[]; category?: string; styles?: { outline?: unknown } }> = json('icons.json')
  const shapes = new Map(
    Object.entries(nodes).map(([icon, shape]) => [
      icon,
      shape.map(([tag, attributes]): Path => {
        if (tag !== 'path') throw new Error(`Tabler's ${icon} has a ${tag}: src/icons/Icon.tsx draws paths only`)
        return Object.keys(attributes).length === 1 && attributes.d ? attributes.d : attributes
      }),
    ]),
  )
  const catalog = Object.values(icons)
    .filter((icon) => icon.styles?.outline && shapes.has(icon.name))
    .map((icon): [string, string] => [icon.name, words(icon.name, [...(icon.tags ?? []), icon.category ?? ''])])
    .sort(([a], [b]) => a.localeCompare(b))
  return { shapes, catalog }
}

/**
 * An icon's tags and category as the catalog keeps them: lowercase words, each once, without those
 * the search finds in its name anyway (a word that starts one of the name's), so the catalog stays
 * small. The search (src/icons/search.ts) finds the same icons by these as by every tag.
 */
function words(name: string, tags: (string | number)[]): string {
  const own = name.split('-')
  const all = tags.flatMap((tag) => String(tag).toLowerCase().split(/[\s-]+/)).filter(Boolean)
  return [...new Set(all)].filter((word) => !own.some((part) => part.startsWith(word))).join(' ')
}
