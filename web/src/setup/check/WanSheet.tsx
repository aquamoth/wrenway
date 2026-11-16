// The WAN in a bottom sheet: what the owner asks for by tapping the WAN row, its address and the
// upstream gateway.
import type { Wan } from '../../api/client'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { internetState } from './internet'

export function WanSheet({ wan, open, onClose }: { wan: Wan; open: boolean; onClose: () => void }) {
  const state = internetState(wan)
  const lease = wan.status.lease
  return (
    <BottomSheet open={open} onClose={onClose} label="Internet">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🌐</span>
        <h2 className="text-xl font-semibold">Internet</h2>
      </div>
      <p className={cx('mt-2 text-sm', state.ok ? 'text-emerald-700' : 'text-amber-700')}>{state.text}</p>
      <h3 className="mt-6 mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase">Details</h3>
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {[
          ['Address', lease?.address ?? '—'],
          ['Upstream gateway', lease?.gateway ?? '—'],
        ].map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </BottomSheet>
  )
}
