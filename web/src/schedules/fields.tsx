// The controls a schedule is set with, as on the schedule form of prototype/daily-phone-ui (variant A):
// its access groups as chips, a block's days as seven round buttons, and its hours as two time
// fields. Each shows its own state: a chosen group or day is filled blue. The new-schedule sheet keeps
// what they say until Create; the schedule's own sheet saves each change as it is made, so there they
// send (`sends`): while the page can't reach the router they are grayed out and do nothing (ui/send.ts).
// Each change is a step on the value shown (`change(current => next)`), so quick taps build on each
// other while the appliance hasn't answered yet (ui/pending.ts).
import { useCallback, useEffect, useRef, useState } from 'react'
import type { BlockSpec, Day } from '../api/client'
import { useGroups } from '../groups/live'
import { GroupIcon } from '../groups/GroupIcon'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { DAY, WEEK } from './words'

/** `items` with `item` added, or taken out when it is in. */
export const toggled = <T,>(items: T[], item: T) => (items.includes(item) ? items.filter((i) => i !== item) : [...items, item])

/** The access groups a schedule can cover, as chips: every group but the Black hole, whose devices are off the network anyway. */
export function GroupChips({ chosen, toggle, sends = false }: { chosen: string[]; toggle: (id: string) => void; sends?: boolean }) {
  const why = useWhy(sends)
  const groups = useGroups()?.filter((g) => g.id !== 'black_hole')
  return (
    <div className="flex flex-wrap gap-2">
      {groups?.map((g) => (
        <button
          key={g.id}
          type="button"
          aria-pressed={chosen.includes(g.id)}
          {...blocked(why)}
          onClick={() => !why && toggle(g.id)}
          className={cx('flex min-h-10 items-center gap-2 rounded-full px-3 text-sm font-medium', chosen.includes(g.id) ? 'bg-blue-600 text-white' : 'bg-white shadow-sm active:bg-slate-50', why && 'cursor-not-allowed opacity-40')}
        >
          <GroupIcon id={g.id} />
          {g.spec.name}
        </button>
      ))}
    </div>
  )
}

/** A block's days, Monday first, as seven round buttons. */
export function DayButtons({ chosen, toggle, sends = false }: { chosen: Day[]; toggle: (day: Day) => void; sends?: boolean }) {
  const why = useWhy(sends)
  return (
    <div className="grid grid-cols-7 gap-1">
      {WEEK.map((day) => (
        <button
          key={day}
          type="button"
          aria-label={DAY[day].name}
          aria-pressed={chosen.includes(day)}
          {...blocked(why)}
          onClick={() => !why && toggle(day)}
          className={cx('aspect-square rounded-full text-sm font-semibold', chosen.includes(day) ? 'bg-blue-600 text-white' : 'bg-white shadow-sm active:bg-slate-50', why && 'cursor-not-allowed opacity-40')}
        >
          {DAY[day].letter}
        </button>
      ))}
    </div>
  )
}

/**
 * A time of day, `HH:MM`, edited in place. It hands on a complete time a moment after the last change,
 * and at once when you leave the field, so typing "2130" makes one change, not three. While you edit,
 * it shows your time, not the appliance's. Its label is above it, or before it in a `row` of a list.
 */
export function TimeField({ label, value, save, sends = false, row = false }: { label: string; value: string; save: (time: string) => void; sends?: boolean; row?: boolean }) {
  const why = useWhy(sends)
  const [draft, setDraft] = useState(value)
  const editing = useRef(false)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const latest = useRef({ value, save })
  latest.current = { value, save }

  useEffect(() => {
    if (!editing.current) setDraft(value)
  }, [value])

  const flush = useCallback((time: string) => {
    clearTimeout(timer.current)
    if (/^\d\d:\d\d$/.test(time) && time !== latest.current.value) latest.current.save(time)
  }, [])

  return (
    <label className={row ? 'flex min-w-0 flex-1 items-center gap-3' : 'block text-sm text-slate-500'}>
      {row ? <span className="min-w-0 flex-1 font-medium">{label}</span> : label}
      <input
        type="time"
        value={draft}
        readOnly={!!why}
        {...blocked(why)}
        onFocus={() => (editing.current = true)}
        onChange={(e) => {
          const time = e.target.value
          setDraft(time)
          clearTimeout(timer.current)
          timer.current = setTimeout(() => flush(time), 600)
        }}
        onBlur={(e) => {
          editing.current = false
          flush(e.target.value)
          if (!e.target.value) setDraft(latest.current.value)
        }}
        className={cx('rounded-xl bg-white px-3 text-base shadow-sm outline-none focus:ring-2 focus:ring-blue-500', row ? 'min-h-11' : 'mt-1 block min-h-12 w-full', why ? 'cursor-not-allowed text-slate-400' : 'text-slate-900')}
      />
    </label>
  )
}

/**
 * One block of a schedule: its days, and the hours its internet is off, from "Off from" to "Back on".
 * `change` takes a step on the block as shown.
 */
export function BlockFields({ block, change, sends = false }: { block: BlockSpec; change: (update: (block: BlockSpec) => BlockSpec) => void; sends?: boolean }) {
  return (
    <div className="space-y-3">
      <DayButtons chosen={block.days} toggle={(day) => change((b) => ({ ...b, days: toggled(b.days, day) }))} sends={sends} />
      <div className="grid grid-cols-2 gap-3">
        <TimeField label="Off from" value={block.start} save={(start) => change((b) => ({ ...b, start }))} sends={sends} />
        <TimeField label="Back on" value={block.end} save={(end) => change((b) => ({ ...b, end }))} sends={sends} />
      </div>
    </div>
  )
}

/** Why a control that `sends` does nothing now: the page can't reach the router. Never for one that doesn't. */
function useWhy(sends: boolean): string | undefined {
  const { hint } = useSend()
  return sends ? hint : undefined
}
