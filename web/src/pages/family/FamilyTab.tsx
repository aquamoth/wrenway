// The Family tab, grown from variant A of prototype/daily-phone-ui: every access group but the Black
// hole, each a card that opens the group, live. Each section is a component of its own, in the order
// the tab shows them; a section of its own (such as the schedules) goes in under the groups.
import { useShownDevices } from '../../devices/shown'
import { useGroups } from '../../groups/live'
import { Section } from '../../ui/Section'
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
  if (!groups || !devices) return null
  return (
    <Section title="Groups">
      <div className="grid gap-3">
        {groups.map((g) => (
          <GroupCard key={g.id} group={g} devices={devices.filter((d) => d.spec.group === g.id).length} />
        ))}
      </div>
    </Section>
  )
}
