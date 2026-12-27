// The WAN in a bottom sheet, opened from the WAN row: the box's ports, where the owner makes any
// port the WAN by hand (wan/WanPorts.tsx), and the WAN's address and upstream gateway. The details
// stay, as "—" with no lease, so the sheet keeps its height and the ports never move under the
// owner's finger.
import type { ReactNode } from 'react'
import type { Wan } from '../../api/client'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { WanPorts } from '../../wan/WanPorts'
import { internetState } from './internet'
import { Address } from '../../ui/CopyButton'

const heading = 'mt-6 mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase'

export function WanSheet({ wan, open, onClose }: { wan: Wan; open: boolean; onClose: () => void }) {
  const state = internetState(wan)
  const lease = wan.status.lease
  return (
    <BottomSheet open={open} onClose={onClose} label="Internet">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🌐</span>
        <h2 className="text-xl font-semibold">Internet</h2>
      </div>
      <p className={cx('mt-2 text-sm', state.color)}>{state.text}</p>
      <h3 id="wan-port" className={heading}>Internet port</h3>
      <WanPorts wan={wan} labelledBy="wan-port" />
      <h3 className={heading}>Details</h3>
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {([
          ['Address', lease?.address ? <Address address={lease.address} /> : '—'],
          ['Upstream gateway', lease?.gateway ? <Address address={lease.gateway} label="Copy gateway" /> : '—'],
        ] as [string, ReactNode][]).map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </BottomSheet>
  )
}
