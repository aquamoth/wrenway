// The shapes of Tabler's icons, as this page has them: those in the main bundle from the start
// (./bundled.ts), and every other one once the chunk it is in has loaded (./bucket.ts, web/tabler.ts).
// A chunk loads the first time an icon in it is to be drawn, once; the picker loads them all.
import { useEffect, useSyncExternalStore } from 'react'
import { bundled, buckets } from 'virtual:tabler/drawn'
import { bucketOf } from './bucket'

/** One path of an icon: its `d` alone, or its attributes where it has more. */
export type Path = string | { d: string; fill?: string; opacity?: string; stroke?: string }

const known = new Map<string, Path[]>(Object.entries(bundled))
/** Each chunk asked for: loading, or loaded. One that failed is forgotten, so it is asked for again. */
const asked = new Map<number, Promise<void>>()
const loaded = new Set<number>()
const listeners = new Set<() => void>()
let version = 0

function loadBucket(n: number): Promise<void> {
  let loading = asked.get(n)
  if (!loading) {
    loading = buckets[n]()
      .then((shapes) => {
        for (const [icon, shape] of Object.entries(shapes)) known.set(icon, shape)
        loaded.add(n)
        version++
        for (const listener of listeners) listener()
      })
      .catch(() => {
        asked.delete(n)
      })
    asked.set(n, loading)
  }
  return loading
}

/** Loads every chunk, for the picker, which draws any icon of the pack. */
export const loadAllShapes = () => Promise.all(buckets.map((_, n) => loadBucket(n))).then(() => undefined)

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/**
 * The shape of one of Tabler's icons, by its name in the pack: `undefined` while the chunk it is in
 * loads, and `null` once it is known that the pack has no such icon.
 */
export function useShape(icon: string | undefined): Path[] | null | undefined {
  useSyncExternalStore(subscribe, () => version)
  const shape = icon ? known.get(icon) : undefined
  const bucket = icon && !shape ? bucketOf(icon) : undefined
  useEffect(() => {
    if (bucket !== undefined) void loadBucket(bucket)
  }, [bucket])
  if (!icon) return null
  if (shape) return shape
  return loaded.has(bucket!) ? null : undefined
}
