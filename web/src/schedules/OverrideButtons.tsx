// A schedule's overrides, as on the schedule page of prototype/daily-phone-ui (variant A): exceptions
// for one block that leave the schedule as it is. Only what can be done now is offered: while a block
// runs, End now and +30 min online (it stops now and starts again in 30 minutes); while none runs,
// Delay 30 min and Skip, which names the block it skips. A deactivated schedule, or one with nothing
// coming up, offers none. Each applies at once, and the line above the buttons follows, as the
// appliance worked it out. While one is on its way the buttons wait, so a second tap can't delay
// twice by mistake.
import { useState } from 'react'
import { api, type Block, type OverrideKind, type Schedule } from '../api/client'
import { when } from './words'

export function OverrideButtons({ schedule }: { schedule: Schedule }) {
  const [busy, setBusy] = useState(false)
  const { running, next } = schedule.status
  if (!schedule.spec.active) return null
  // A refusal needs no words of its own: it comes from a block that started or ended meanwhile, and
  // the buttons have changed to what can be done now by the time it arrives.
  const make = async (kind: OverrideKind, block: Block) => {
    setBusy(true)
    try {
      await api.POST('/api/v1/schedules/{id}/overrides', { params: { path: { id: schedule.id } }, body: { kind, block: block.scheduled_start } })
    } finally {
      setBusy(false)
    }
  }
  const offers: [string, OverrideKind, Block][] =
    running ? [['End now', 'end', running], ['+30 min online', 'delay', running]]
    : next ? [['Delay 30 min', 'delay', next], [`Skip ${when(next.start)}`, 'skip', next]]
    : []
  if (offers.length === 0) return null
  return (
    <div className="mt-2 grid grid-cols-2 gap-2">
      {offers.map(([label, kind, block]) => (
        <button
          key={kind}
          type="button"
          disabled={busy}
          onClick={(e) => {
            // A button blurs after a tap, so no focus ring lingers on one that stays on screen.
            e.currentTarget.blur()
            void make(kind, block)
          }}
          className="min-h-11 rounded-xl font-semibold text-blue-600 active:bg-blue-50 disabled:opacity-40"
        >
          {label}
        </button>
      ))}
    </div>
  )
}
