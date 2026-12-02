// One schedule in a bottom sheet, grown from the schedule page of prototype/daily-phone-ui (variant
// A): its name, renamed in place; what it is doing now, as the appliance worked it out, with the
// overrides it offers now under it (skip, delay, end); its access groups and its blocks, each change
// saved as it is made (no Edit, no Save); and in its action bar, Deactivate or Activate, and Delete,
// which asks again in place before it deletes.
import { useState } from 'react'
import { api, MAX_NAME, type Schedule, type ScheduleSpec } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { InlineField } from '../ui/InlineField'
import type { SheetProps } from '../ui/sheets'
import { usePending } from '../ui/pending'
import { Section } from '../ui/Section'
import { BlockFields, GroupChips, toggled } from './fields'
import { useSchedule } from './live'
import { OverrideButtons } from './OverrideButtons'
import { doing } from './words'

/**
 * Saves a change to a schedule's spec; resolves `false` when the appliance refused it. A refusal shows
 * over the screen, but a name's: its field outlines red.
 */
async function change(id: string, spec: Partial<ScheduleSpec>): Promise<boolean> {
  const { refusal } = await write(api.PATCH('/api/v1/schedules/{id}', { params: { path: { id } }, body: { spec } }), spec.name === undefined ? {} : IN_PLACE)
  return !refusal
}

export function ScheduleSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const schedule = useSchedule(id)
  const [deleting, setDeleting] = useState(false)
  if (!schedule) return null
  const { name, active } = schedule.spec
  const actions: Action[] = deleting
    ? [
        { label: 'Keep it', local: true, onClick: () => setDeleting(false) },
        { label: `Delete ${name}`, primary: true, leaves: true, onClick: () => write(api.DELETE('/api/v1/schedules/{id}', { params: { path: { id } } })) },
      ]
    : [
        { label: active ? 'Deactivate' : 'Activate', onClick: () => change(id, { active: !active }) },
        { label: 'Delete', local: true, onClick: () => setDeleting(true) },
      ]
  return (
    <BottomSheet open={open} onClose={onClose} label={name} actions={actions}>
      <InlineField label="Name" value={name} save={(name) => change(id, { name })} maxLength={MAX_NAME} />
      <ScheduleDoing schedule={schedule} />
      <ScheduleGroups schedule={schedule} />
      <ScheduleBlocks schedule={schedule} />
    </BottomSheet>
  )
}

/** What the schedule is doing now (running until, next, or deactivated), and the overrides it offers now. */
function ScheduleDoing({ schedule }: { schedule: Schedule }) {
  return (
    <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
      <p className="font-medium">{doing(schedule) || 'Nothing coming up'}</p>
      <OverrideButtons schedule={schedule} />
    </div>
  )
}

/**
 * The access groups it covers. The last one stays: a schedule covers at least one. Quick taps build
 * on each other (ui/pending.ts).
 */
function ScheduleGroups({ schedule }: { schedule: Schedule }) {
  const [groups, step] = usePending(schedule.spec.groups, (groups) => change(schedule.id, { groups }))
  const toggle = (group: string) =>
    step((current) => {
      const next = toggled(current, group)
      return next.length > 0 ? next : current
    })
  return (
    <Section title="Groups">
      <GroupChips chosen={groups} toggle={toggle} sends />
    </Section>
  )
}

/**
 * Its blocks: each one's days and hours. A block keeps at least one day. The blocks are saved whole,
 * so a change to one builds on every change made to them before it is answered (ui/pending.ts).
 */
function ScheduleBlocks({ schedule }: { schedule: Schedule }) {
  const [blocks, step] = usePending(schedule.spec.blocks, (blocks) => change(schedule.id, { blocks }))
  return blocks.map((block, n) => (
    <Section key={n} title="Internet off">
      <BlockFields
        sends
        block={block}
        change={(update) =>
          step((current) =>
            current.map((b, i) => {
              if (i !== n) return b
              const changed = update(b)
              return changed.days.length > 0 ? changed : b
            }),
          )
        }
      />
    </Section>
  ))
}
