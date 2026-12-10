// The virtual modules web/tabler.ts makes of Tabler Icons' outline set, at build time.

declare module 'virtual:tabler/drawn' {
  /** One path of an icon: its `d` alone, or its attributes where it has more (`fill`, `opacity`, `stroke`). */
  type Path = string | { d: string; fill?: string; opacity?: string; stroke?: string }
  /** The shapes of the icons in the main bundle (src/icons/bundled.ts), by their names in the pack. */
  export const bundled: Record<string, Path[]>
  /** A loader for each chunk of every other icon's shape (src/icons/bucket.ts). */
  export const buckets: (() => Promise<Record<string, Path[]>>)[]
  /** A loader for every icon's name with its tags and category, for the picker's search. */
  export const catalog: () => Promise<[name: string, tags: string][]>
}
