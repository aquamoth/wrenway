// Which lazily loaded chunk of Tabler's shapes holds an icon, by its name in the pack (such as
// `device-laptop`). The build splits the pack's shapes into BUCKETS chunks by this (web/tabler.ts),
// and the web UI loads only the chunk it needs to draw an icon (./shapes.ts), so both must agree.
// FNV-1a: cheap, and it spreads the names evenly.

export const BUCKETS = 32

export function bucketOf(name: string): number {
  let hash = 0x811c9dc5
  for (let i = 0; i < name.length; i++) {
    hash ^= name.charCodeAt(i)
    hash = Math.imul(hash, 0x01000193) >>> 0
  }
  return hash % BUCKETS
}
