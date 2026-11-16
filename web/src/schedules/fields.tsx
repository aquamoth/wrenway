// The controls a schedule is set with, as on the schedule form of prototype/daily-phone-ui (variant A):
// its access groups as chips, a block's days as seven round buttons, and its hours as two time
// fields. Each shows its own state: a chosen group or day is filled blue. The new-schedule sheet keeps
// what they say until Create; the schedule's own sheet saves each change as it is made.
import { useCallback, useEffect, useRef, useState } from 'react'
import type { BlockSpec, Day } from '../api/client'
import { useGroups } from '../groups/live'
import { lookOf } from '../groups/look'
import { cx } from '../ui/cx'
import { LETTER, WEEK } from './words'

/** `items` with `item` added, or taken out when it is in. */
export const toggled = <T,>(items: T[], item: T) => (items.includes(item) ? items.filter((i) => i !== item) : [...items, item])

/** The access groups a schedule can cover, as chips: every group but the Black hole, whose devices are off the network anyway. */
export function GroupChips({ chosen, toggle }: { chosen: string[]; toggle: (id: string) => void }) {
  const groups = useGroups()?.filter((g) => g.id !== 'black_hole')
  return (
    <div className="flex flex-wrap gap-2">
      {groups?.map((g) => (
        <button
          key={g.id}
          type="button"
          aria-pressed={chosen.includes(g.id)}
          onClick={() => toggle(g.id)}
          className={cx('flex min-h-10 items-center gap-2 rounded-full px-3 text-sm font-medium', chosen.includes(g.id) ? 'bg-blue-600 text-white' : 'bg-white shadow-sm active:bg-slate-50')}
        >
          <span aria-hidden="true">{lookOf(g.id).icon}</span>
          {g.spec.name}
        </button>
      ))}
    </div>
  )
}

const DAY_NAME: Record<Day, string> = {
  monday: 'Monday',
  tuesday: 'Tuesday',
  wednesday: 'Wednesday',
  thursday: 'Thursday',
  friday: 'Friday',
  saturday: 'Saturday',
  sunday: 'Sunday',
}

/** A block's days, Monday first, as seven round buttons. */
export function DayButtons({ chosen, toggle }: { chosen: Day[]; toggle: (day: Day) => void }) {
  return (
    <div className="grid grid-cols-7 gap-1">
      {WEEK.map((day) => (
        <button
          key={day}
          type="button"
          aria-label={DAY_NAME[day]}
          aria-pressed={chosen.includes(day)}
          onClick={() => toggle(day)}
          className={cx('aspect-square rounded-full text-sm font-semibold', chosen.includes(day) ? 'bg-blue-600 text-white' : 'bg-white shadow-sm active:bg-slate-50')}
        >
          {LETTER[day]}
        </button>
      ))}
    </div>
  )
}

/**
 * A time of day, `HH:MM`, edited in place. It hands on a complete time a moment after the last change,
 * and at once when you leave the field, so typing "2130" makes one change, not three. While you edit,
 * it shows your time, not the appliance's.
 */
export function TimeField({ label, value, save }: { label: string; value: string; save: (time: string) => void }) {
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
    <label className="block text-sm text-slate-500">
      {label}
      <input
        type="time"
        value={draft}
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
        className="mt-1 block min-h-12 w-full rounded-xl bg-white px-3 text-base text-slate-900 shadow-sm outline-none focus:ring-2 focus:ring-blue-500"
      />
    </label>
  )
}

/** One block of a schedule: its days, and the hours its internet is off, from "Off from" to "Back on". */
export function BlockFields({ block, change }: { block: BlockSpec; change: (block: BlockSpec) => void }) {
  return (
    <div className="space-y-3">
      <DayButtons chosen={block.days} toggle={(day) => change({ ...block, days: toggled(block.days, day) })} />
      <div className="grid grid-cols-2 gap-3">
        <TimeField label="Off from" value={block.start} save={(start) => change({ ...block, start })} />
        <TimeField label="Back on" value={block.end} save={(end) => change({ ...block, end })} />
      </div>
    </div>
  )
}
