// Schedules in a white card, one row each, as the schedules on prototype/daily-phone-ui (variant A):
// its name; its hours, days and access groups; what it is doing now, as its status line; and a
// chevron. A deactivated schedule's row is dimmed. A row opens the schedule's sheet. A short line
// instead while there are none, and nothing until the appliance has said.
import type { Schedule } from '../api/client'
import { useOpenSheet } from '../daily/sheets'
import { useGroups } from '../groups/live'
import { cx } from '../ui/cx'
import { ScheduleSheet } from './ScheduleSheet'
import { days, doing, hours } from './words'

export function ScheduleList({ schedules, empty }: { schedules: Schedule[] | undefined; empty: string }) {
  if (!schedules) return null
  if (schedules.length === 0) return <p className="px-1 text-sm text-slate-500">{empty}</p>
  return (
    <div className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
      {schedules.map((s) => <ScheduleRow key={s.id} schedule={s} />)}
    </div>
  )
}

function ScheduleRow({ schedule }: { schedule: Schedule }) {
  const openSheet = useOpenSheet()
  const groups = useGroups()
  const { name, blocks, active } = schedule.spec
  const hoursAndDays = blocks.map((b) => `${hours(b)} · ${days(b.days)}`).join(', ')
  const who = schedule.spec.groups.map((id) => groups?.find((g) => g.id === id)?.spec.name ?? id).join(', ')
  return (
    <button
      type="button"
      onClick={() => openSheet((sheet) => <ScheduleSheet id={schedule.id} {...sheet} />)}
      className={cx('flex min-h-14 w-full items-center gap-3 py-3 text-left active:bg-slate-50', !active && 'opacity-40')}
    >
      <span className="min-w-0 flex-1">
        <span className="block truncate font-semibold">{name}</span>
        <span className="block truncate text-xs text-slate-500">{`${hoursAndDays} · ${who}`}</span>
        <span className="block truncate text-xs text-slate-700">{doing(schedule)}</span>
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
