// A new schedule, in a bottom sheet, as the schedule form of prototype/daily-phone-ui (variant A) has
// it: its name, its access groups, and one block of days and hours, Monday to Friday from 21:00 to
// 07:00 until changed. A schedule that doesn't exist yet has nothing to save its fields to, so they
// are kept here until Create, the sheet's one primary action, which says what it still needs while
// it can't be used. The sheet closes once the appliance has made the schedule; should it refuse,
// the sheet stays, with the reason in Create's label. Dismissing the sheet drops the schedule.
import { useEffect, useState } from 'react'
import { api, isUnreachable, MAX_NAME, type BlockSpec } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import { BottomSheet } from '../ui/BottomSheet'
import type { SheetProps } from '../ui/sheets'
import { Section } from '../ui/Section'
import { BlockFields, GroupChips, toggled } from './fields'
import { WEEK } from './words'

export function NewScheduleSheet({ open, onClose }: SheetProps) {
  const [name, setName] = useState('')
  const [groups, setGroups] = useState<string[]>([])
  const [block, setBlock] = useState<BlockSpec>({ days: WEEK.slice(0, 5), start: '21:00', end: '07:00' })
  const [refused, setRefused] = useState<string | null>(null)
  // A change to the schedule makes the last refusal old news.
  useEffect(() => setRefused(null), [name, groups, block])
  const needs = !name.trim() ? 'a name' : groups.length === 0 ? 'a group' : block.days.length === 0 ? 'a day' : null
  const create = async () => {
    // The client's words for a request that didn't get through say nothing about the schedule: they
    // go over the screen, not into Create.
    const { refusal } = await write(api.POST('/api/v1/schedules', { body: { spec: { name: name.trim(), groups, blocks: [block] } } }), IN_PLACE)
    if (!refusal) onClose()
    else if (!isUnreachable(refusal)) setRefused(refusal.message)
  }
  const label = needs ? `Create · needs ${needs}` : refused ? `Create · ${refused}` : 'Create'
  return (
    <BottomSheet open={open} onClose={onClose} label="New schedule" actions={[{ label, primary: true, disabled: !!needs, onClick: create }]}>
      <h2 className="px-1 text-xl font-semibold">New schedule</h2>
      <Section title="Name">
        <div className="rounded-xl bg-white px-3 shadow-sm ring-2 ring-transparent focus-within:ring-blue-500">
          <input
            aria-label="Name"
            value={name}
            placeholder="Bedtime"
            maxLength={MAX_NAME}
            autoComplete="off"
            onChange={(e) => setName(e.target.value)}
            className="min-h-12 w-full bg-transparent text-base outline-none"
          />
        </div>
      </Section>
      <Section title="Groups">
        <GroupChips chosen={groups} toggle={(id) => setGroups((groups) => toggled(groups, id))} />
      </Section>
      <Section title="Internet off">
        <BlockFields block={block} change={(update) => setBlock(update)} />
      </Section>
    </BottomSheet>
  )
}
