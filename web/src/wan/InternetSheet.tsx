// The internet in a bottom sheet, opened from the check page's row, from the map and from Home's card
// while it is down: whether there is any, what the owner has it come over, a
// port or mobile internet (wan/WanPorts.tsx), and the address and upstream gateway on the line in use. The
// details stay, as "—" with no lease, so the sheet keeps its height and the ports never move under the
// owner's finger.
//
// Once the router is activated (`daily`) it has the home's traffic too, and when what is still open on
// mobile internet moves back to the cable (#507).
import type { ReactNode } from 'react'
import { api, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { HOME } from '../traffic/sources'
import { TrafficRow } from '../traffic/TrafficRow'
import { BottomSheet } from '../ui/BottomSheet'
import { Address } from '../ui/CopyButton'
import { cx } from '../ui/cx'
import { usePending } from '../ui/pending'
import { blocked, useSend } from '../ui/send'
import type { SheetProps } from '../ui/sheets'
import { down, internetState, phoneInUse, trouble } from './internet'
import { Warning } from './Warning'
import { WanPorts } from './WanPorts'

const heading = 'mt-6 mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase'

export function InternetSheet({ open, onClose, daily = false }: SheetProps & { daily?: boolean }) {
  const wan = useLive('wans')?.[0]
  if (!wan) return null
  const state = internetState(wan)
  const lease = (phoneInUse(wan) ?? wan.status).lease
  return (
    <BottomSheet open={open} onClose={onClose} label="Internet">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">🌐</span>
        <h2 className="text-xl font-semibold">Internet</h2>
      </div>
      <p className={cx('mt-2 text-sm', state.color)}>{state.text}</p>
      {daily && down(wan) && <Warning title="The internet is down">{trouble(wan)}</Warning>}
      <h3 id="wan-port" className={heading}>Internet connection</h3>
      <WanPorts wan={wan} labelledBy="wan-port" />
      {daily && <TrafficRow of={HOME} />}
      {daily && wan.spec.port != null && wan.spec.mobile && (
        <>
          <h3 className={heading}>When the internet is back</h3>
          <MoveBack value={wan.spec.end_mobile_after} id={wan.id} />
        </>
      )}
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

type After = Schemas['EndMobileAfter']

const AFTER: Record<After, string> = {
  at_once: 'At once',
  one_minute: 'After 1 minute',
  five_minutes: 'After 5 minutes',
  fifteen_minutes: 'After 15 minutes',
  never: 'Never',
}

/** When what is still open on mobile internet is ended, so that it opens again on the cable. */
function MoveBack({ value, id }: { value: After; id: string }) {
  const { hint } = useSend()
  const [chosen, step] = usePending(value, async (end_mobile_after: After) => !(await write(api.PATCH('/api/v1/wans/{id}', { params: { path: { id } }, body: { spec: { end_mobile_after } } }))).refusal)
  return (
    <label className="flex min-h-14 items-center gap-3 rounded-2xl bg-white px-4 py-2 shadow-sm">
      <span className="min-w-0 flex-1 font-medium">Move open connections back</span>
      <select
        value={chosen}
        disabled={!!hint}
        {...blocked(hint)}
        onChange={(e) => {
          const next = e.target.value as After
          step(() => next)
        }}
        className={cx('min-h-11 rounded-xl border-r-12 border-transparent bg-slate-100 pl-2 text-base outline-none focus:ring-2 focus:ring-blue-500', hint ? 'cursor-not-allowed text-slate-400' : 'text-slate-900')}
      >
        {Object.entries(AFTER).map(([after, name]) => <option key={after} value={after}>{name}</option>)}
      </select>
    </label>
  )
}
