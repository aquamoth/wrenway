// A port's PoE, under the line of the selected port on a switch's port panel (#237): what it is doing,
// as the switch last told it, and on an adopted switch whose PoE the router sets
// (`status.adoption.sets_poe`), a switch that turns it on or off, as the owner has it
// (`spec.poe_off`). The router keeps it so; until the switch has followed, the words say it is turning
// on or off (#337).
// Its toggle tells both (#341): the thumb where the owner put it, the track coloured as the switch has it
// now, so a change under way shows as a thumb on one side of a track still of the other's colour.
// A port without PoE has no line.
import type { Infrastructure } from '../api/client'
import { api } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { poeState, poeText, type Poe } from './poe'

export function PoeLine({ item, port, poe }: { item: Infrastructure; port: number; poe: Poe }) {
  const { hint, pending, send } = useSend()
  const sets = !!item.status.adoption?.sets_poe
  const state = poeState(item, port, poe)
  const on = state.on
  const busy = pending === 'poe'
  const turn = (on: boolean) =>
    send('poe', () => write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec: { poe: { [port]: on } } } })))
  const words = (
    <>
      <span className="font-medium">PoE</span>
      <span className="flex-1 text-slate-500">{poeText(poe, state)}</span>
    </>
  )
  if (!sets) return <p className="mt-2 flex gap-2 text-sm">{words}</p>
  return (
    <label className={cx('relative mt-2 flex min-h-12 items-center gap-2 text-sm', hint && 'text-slate-400')}>
      {words}
      {busy && <Spinner />}
      <input
        type="checkbox"
        role="switch"
        aria-label={`PoE on port ${port}`}
        checked={on}
        {...blocked(hint)}
        disabled={!!hint || busy}
        onChange={() => turn(!on)}
        className="peer absolute inset-0 size-full cursor-pointer appearance-none opacity-0 disabled:cursor-not-allowed"
      />
      <span
        aria-hidden="true"
        data-switch-has={poe.on ? 'on' : 'off'}
        className={cx('relative h-7 w-12 shrink-0 rounded-full transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-blue-600 after:absolute after:top-0.5 after:left-0.5 after:size-6 after:rounded-full after:bg-white after:shadow after:transition-transform peer-checked:after:translate-x-5', poe.on ? 'bg-blue-600' : 'bg-slate-300')}
      />
    </label>
  )
}
