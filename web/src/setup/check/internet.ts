import type { Wan } from '../../api/client'

/** The internet check's state in a few words, and whether it is fine: what the WAN row shows. */
export function internetState(wan: Wan): { text: string; ok: boolean } {
  const { port } = wan.spec
  if (port == null || !wan.status.lease) return { text: 'No internet cable', ok: false }
  if (!wan.status.internet) return { text: `Port ${port} · No internet`, ok: false }
  return { text: `Port ${port} · Connected`, ok: true }
}
