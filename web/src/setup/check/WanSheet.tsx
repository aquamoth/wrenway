// The WAN in a bottom sheet, opened from the WAN row: the box's ports, where the owner makes any
// port the WAN by hand (with a cable in it or not), and the WAN's address and upstream gateway. A
// tap on a port applies at once, as every edit in a sheet does; the chosen port is the one drawn in
// blue, and a port the appliance refused is outlined red. The details stay, as "—" with no lease,
// so the sheet keeps its height and the ports never move under the owner's finger.
import { useState } from 'react'
import { api, type Wan } from '../../api/client'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { internetState } from './internet'

const heading = 'mt-6 mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase'

export function WanSheet({ wan, open, onClose }: { wan: Wan; open: boolean; onClose: () => void }) {
  const state = internetState(wan)
  const lease = wan.status.lease
  const [refused, setRefused] = useState<number | null>(null)
  const choose = async (port: number) => {
    setRefused(null)
    const { error } = await api.PATCH('/api/v1/wans/{id}', { params: { path: { id: wan.id } }, body: { spec: { port } } }).catch(() => ({ error: true }))
    if (error) setRefused(port)
  }
  return (
    <BottomSheet open={open} onClose={onClose} label="Internet">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🌐</span>
        <h2 className="text-xl font-semibold">Internet</h2>
      </div>
      <p className={cx('mt-2 text-sm', state.color)}>{state.text}</p>
      <h3 id="wan-port" className={heading}>Internet port</h3>
      <div role="radiogroup" aria-labelledby="wan-port" className="grid grid-cols-4 gap-2">
        {wan.status.ports.map((port) => (
          <Port key={port} port={port} chosen={port === wan.spec.port} refused={port === refused} onChoose={() => choose(port)} />
        ))}
      </div>
      <h3 className={heading}>Details</h3>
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

/** One port of the box, drawn as its socket with its number under it, as in the prototype. */
function Port({ port, chosen, refused, onChoose }: { port: number; chosen: boolean; refused: boolean; onChoose: () => void }) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      aria-label={`Port ${port}`}
      onClick={(e) => {
        e.currentTarget.blur()
        onChoose()
      }}
      className={cx('flex flex-col items-center gap-1 rounded-xl bg-white py-2 shadow-sm ring-2', chosen ? 'ring-blue-600' : refused ? 'ring-red-500' : 'ring-transparent')}
    >
      <span className={cx('flex h-10 w-12 items-end justify-center rounded-md border-2 pb-1', chosen ? 'border-blue-600 bg-blue-50' : 'border-slate-300')} aria-hidden="true">
        <span className={cx('h-3 w-6 rounded-sm', chosen ? 'bg-blue-600' : 'bg-slate-700')} />
      </span>
      <span className={cx('text-sm font-semibold', chosen ? 'text-blue-700' : 'text-slate-600')}>{port}</span>
    </button>
  )
}
