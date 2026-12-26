// The Family tab, grown from variant A of prototype/daily-phone-ui: every access group but the Black
// hole, each a card that opens the group, live, "+ New group" right of the section's title, and under them
// Connections, which opens the grid of which group may connect to which (#454). Each section is a component of its own, in the order
// the tab shows them; a section of its own (such as the schedules) goes in under the groups.
import { useShownDevices } from '../../devices/shown'
import { ConnectionsRow } from '../../groups/Connections'
import { useGroups } from '../../groups/live'
import { NewGroupSheet } from '../../groups/NewGroupSheet'
import { Section } from '../../ui/Section'
import { useOpenSheet } from '../../ui/sheets'
import { GroupCard } from './GroupCard'
import { Schedules } from './Schedules'

export function FamilyTab() {
  return (
    <div>
      <h1 className="mt-6 text-2xl font-bold">Family</h1>
      <Groups />
      <Schedules />
    </div>
  )
}

/** The access groups whose devices people use: all but the Black hole, whose devices are off the network for good; each counts the devices the web UI shows. */
function Groups() {
  const groups = useGroups()?.filter((g) => g.id !== 'black_hole')
  const devices = useShownDevices()
  const openSheet = useOpenSheet()
  if (!groups || !devices) return null
  const add = (
    <button type="button" onClick={() => openSheet((sheet) => <NewGroupSheet {...sheet} />)} className="text-sm font-semibold text-blue-600">
      + New group
    </button>
  )
  return (
    <Section title="Groups" action={add}>
      <div className="grid gap-3">
        {groups.map((g) => (
          <GroupCard key={g.id} group={g} devices={devices.filter((d) => d.spec.group === g.id).length} />
        ))}
      </div>
      <ConnectionsRow />
    </Section>
  )
}
