// The Family tab's schedules, under the groups, as on variant A of prototype/daily-phone-ui: every
// schedule, live, each opening its own sheet, and "+ New schedule" right of the section's title.
import { useOpenSheet } from '../../daily/sheets'
import { useSchedules } from '../../schedules/live'
import { NewScheduleSheet } from '../../schedules/NewScheduleSheet'
import { ScheduleList } from '../../schedules/ScheduleList'
import { Section } from '../../ui/Section'

export function Schedules() {
  const openSheet = useOpenSheet()
  const add = (
    <button type="button" onClick={() => openSheet((sheet) => <NewScheduleSheet {...sheet} />)} className="text-sm font-semibold text-blue-600">
      + New schedule
    </button>
  )
  return (
    <Section title="Schedules" action={add}>
      <ScheduleList schedules={useSchedules()} empty="No schedules." />
    </Section>
  )
}
