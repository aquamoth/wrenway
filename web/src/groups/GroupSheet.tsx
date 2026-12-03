// One access group in a bottom sheet, grown from the group page of prototype/daily-phone-ui (variant
// A): its head (icon and name, renamed in place unless the appliance keeps the name fixed), its pause
// button, a word on what the group is for, its devices, each opening its own sheet over this one, and
// its technical details (its VLAN ID, for setting up a switch by hand).
// Each part is a component of its own, in the order the sheet shows them; a control for the group goes
// in under the head, and a section of its own (such as its schedules) above its devices.
import { api, MAX_NAME, type Group } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import type { SheetProps } from '../ui/sheets'
import { DeviceList } from '../devices/DeviceList'
import { useSchedules } from '../schedules/live'
import { ScheduleList } from '../schedules/ScheduleList'
import { BottomSheet } from '../ui/BottomSheet'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { GroupPause } from './GroupPause'
import { useGroup } from './live'
import { lookOf } from './look'

export function GroupSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const group = useGroup(id)
  if (!group) return null
  return (
    <BottomSheet open={open} onClose={onClose} label={group.spec.name}>
      <GroupHead group={group} />
      <div className="mt-4">
        <GroupPause group={group} wide />
      </div>
      <GroupAbout group={group} />
      <GroupSchedules group={group} />
      <GroupDevices group={group} />
      <GroupDetails group={group} />
    </BottomSheet>
  )
}

/** The schedules that cover the group, live, each opening its own sheet over this one; nothing while none does. */
function GroupSchedules({ group }: { group: Group }) {
  const schedules = useSchedules()?.filter((s) => s.spec.groups.includes(group.id))
  if (!schedules?.length) return null
  return (
    <Section title="Schedules">
      <ScheduleList schedules={schedules} empty="" />
    </Section>
  )
}

/** The group's icon and name: an inline field, or a plain heading for a group whose name is fixed. */
function GroupHead({ group }: { group: Group }) {
  const rename = async (name: string) => !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec: { name } } }), IN_PLACE)).refusal
  return (
    <div className="flex items-center gap-3">
      <span className="text-4xl" aria-hidden="true">{lookOf(group.id).icon}</span>
      {group.status.fixed ? (
        <h2 className="min-w-0 flex-1 truncate px-3 text-xl font-semibold">{group.spec.name}</h2>
      ) : (
        <InlineField label="Name" value={group.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      )}
    </div>
  )
}

/** What the group is for, where the web UI has words for it, and for a fixed group, that it is. */
function GroupAbout({ group }: { group: Group }) {
  const { about } = lookOf(group.id)
  if (!about && !group.status.fixed) return null
  return (
    <p className="mt-4 rounded-2xl bg-white p-4 text-sm text-slate-600 shadow-sm">
      {about}
      {group.status.fixed && ' Built in: its name and rules are fixed.'}
    </p>
  )
}

/** Every device in the group, live. */
function GroupDevices({ group }: { group: Group }) {
  const devices = useLive('devices')?.filter((d) => d.spec.group === group.id)
  return (
    <Section title="Devices">
      <DeviceList devices={devices} empty="No devices." />
    </Section>
  )
}

/** What the appliance picked for the group, technical: its VLAN ID, which a switch set up by hand needs. */
function GroupDetails({ group }: { group: Group }) {
  const rows: [string, string][] = [['VLAN ID', group.spec.vlan?.toString() ?? '—']]
  return (
    <Section title="Details">
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </Section>
  )
}
