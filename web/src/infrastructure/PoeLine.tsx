// A port's PoE, under the line of the selected port on a switch's port panel (#237): what it powers, as
// the switch last told it, and on an adopted switch whose PoE the router sets
// (`status.adoption.sets_poe`), a switch that turns it on or off, as the owner has it
// (`spec.poe_off`). The router keeps it so; until the switch has followed, the track still has the
// other colour (ui/Switch.tsx, #341). No word says "On", "Off" or "Turning off…" beside it: the switch
// does (#364). A port without PoE on a switch that has some keeps the line's room, so nothing moves
// when another port is tapped.
import type { Infrastructure } from '../api/client'
import { api } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { Switch } from '../ui/Switch'
import { poeState, poeText, type Poe } from './poe'

export function PoeLine({ item, port, poe }: { item: Infrastructure; port: number; poe?: Poe | null }) {
  const { hint, pending, send } = useSend()
  const sets = !!item.status.adoption?.sets_poe
  const line = cx('mt-2 flex items-center gap-2 text-sm', sets ? 'min-h-12' : 'min-h-5')
  if (!poe) return <div className={line} />
  const busy = pending === 'poe'
  const turn = (on: boolean) =>
    send('poe', () => write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec: { poe: { [port]: on } } } })))
  return (
    <div className={line}>
      <span className="font-medium">PoE</span>
      <span className="flex-1 text-slate-500">{poeText(poe, sets)}</span>
      {busy && <Spinner />}
      {sets && <Switch label={`PoE on port ${port}`} on={poeState(item, port, poe).on} has={poe.on} hint={hint} busy={busy} onChange={turn} />}
    </div>
  )
}
