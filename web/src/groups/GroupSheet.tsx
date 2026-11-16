// One access group in a bottom sheet, grown from the group page of prototype/daily-phone-ui (variant
// A): its head (icon and name, renamed in place unless the appliance keeps the name fixed), a word on
// what a fixed group is for, and its devices, each opening its own sheet over this one. Each part is
// a component of its own, in the order the sheet shows them; a control for the group goes in under
// the head, and a section of its own (such as its schedules) above its devices.
import { api, type Group } from '../api/client'
import { useLive } from '../api/live'
import type { SheetProps } from '../daily/sheets'
import { DeviceRow } from '../devices/DeviceRow'
import { BottomSheet } from '../ui/BottomSheet'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { useGroup } from './live'
import { lookOf } from './look'

export function GroupSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const group = useGroup(id)
  if (!group) return null
  return (
    <BottomSheet open={open} onClose={onClose} label={group.spec.name}>
      <GroupHead group={group} />
      <GroupNotice group={group} />
      <GroupDevices group={group} />
    </BottomSheet>
  )
}

/** The group's icon and name: an inline field, or a plain heading for a group whose name is fixed. */
function GroupHead({ group }: { group: Group }) {
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec: { name } } })
    return !error
  }
  return (
    <div className="flex items-center gap-3">
      <span className="text-4xl" aria-hidden="true">{lookOf(group.id).icon}</span>
      {group.status.fixed ? (
        <h2 className="min-w-0 flex-1 truncate px-3 text-xl font-semibold">{group.spec.name}</h2>
      ) : (
        <InlineField label="Name" value={group.spec.name} save={rename} maxLength={64} className="min-w-0 flex-1" />
      )}
    </div>
  )
}

/** What a fixed group is for, and that its name and rules are the appliance's. */
const NOTICES: Record<string, string> = {
  visitors: "For guests' devices: internet, but cut off from everything at home.",
  untrusted: "Where devices the appliance doesn't recognise land. They can't reach anything at home.",
  black_hole: 'Its devices seem online to themselves, but every packet is logged and dropped.',
}

function GroupNotice({ group }: { group: Group }) {
  if (!group.status.fixed) return null
  return (
    <p className="mt-4 rounded-2xl bg-white p-4 text-sm text-slate-600 shadow-sm">
      {NOTICES[group.id]} Built in: its name and rules are fixed.
    </p>
  )
}

/** Every device in the group, live. */
function GroupDevices({ group }: { group: Group }) {
  const devices = useLive('devices')?.filter((d) => d.spec.group === group.id)
  return (
    <Section title="Devices">
      {devices?.length === 0 && <p className="px-1 text-sm text-slate-500">No devices.</p>}
      {devices && devices.length > 0 && (
        <div className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
          {devices.map((d) => <DeviceRow key={d.id} device={d} />)}
        </div>
      )}
    </Section>
  )
}
