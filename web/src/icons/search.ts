// The icon picker's search (./IconPicker.tsx): Tabler's icons by their names and the tags Tabler
// gives each (web/tabler.ts puts both in the catalog). Every word typed must match the start of a
// word of the icon's name or of one of its tags; the closest come first: the name itself, then names
// that start with what was typed, then names with every word in them, then the rest by their tags.

/** One icon of the pack: its name, and its tags and category, as one line of words. */
export type Entry = [name: string, tags: string]

/** The names of the icons that match `query`, best first, at most `limit`; with the total that matched. */
export function search(catalog: Entry[], query: string, limit: number): { names: string[]; total: number } {
  const words = query.toLowerCase().split(/[\s-]+/).filter(Boolean)
  if (!words.length) return { names: [], total: 0 }
  const typed = words.join('-')
  const scored: [number, string][] = []
  for (const [name, tags] of catalog) {
    const own = name.split('-')
    const all = [...own, ...tags.toLowerCase().split(/[\s-]+/)]
    if (!words.every((w) => all.some((word) => word.startsWith(w)))) continue
    const rank = name === typed ? 0 : name.startsWith(typed) ? 1 : words.every((w) => own.some((word) => word.startsWith(w))) ? 2 : 3
    scored.push([rank, name])
  }
  scored.sort(([a, x], [b, y]) => a - b || x.length - y.length || x.localeCompare(y))
  return { names: scored.slice(0, limit).map(([, name]) => name), total: scored.length }
}
