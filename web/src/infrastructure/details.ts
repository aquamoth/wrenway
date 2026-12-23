// What the details of an adopted switch or access point say beside what every one has (#364), each a
// row of a word or two: what its guard does against other DHCP servers, and how the household's Wi-Fi
// is on an access point. Plain logic, no drawing.
import type { Infrastructure, Schemas } from '../api/client'
import type { SetupLine } from './stage'

export type DetailRow = { label: string; value: SetupLine }

/** Whether it keeps other DHCP servers' answers and IPv6 router advertisements from its clients. */
export function guardRow(adoption: Schemas['Adoption']): DetailRow {
  const value: SetupLine = adoption.guarded_uplink
    ? { tone: 'plain', text: 'Blocked' }
    : adoption.guard_unavailable
      ? { tone: 'plain', text: 'Not blocked' }
      : { tone: 'plain', text: 'Unknown' }
  return { label: 'Other DHCP servers', value }
}

/** The household's Wi-Fi on an adopted access point, and what it does with groups and roaming; nothing while it is offline. */
export function wifiRows(item: Infrastructure): DetailRow[] {
  const adoption = item.status.adoption
  if (item.spec.kind !== 'access_point' || adoption?.state !== 'adopted' || !item.status.online) return []
  const radio = adoption.radio
  if (!radio) return [{ label: 'Wi-Fi', value: { tone: 'plain', text: 'Starts at Activate' } }]
  const caps = radio.capabilities
  const restored = radio.restored && caps?.restores_hand_edits !== false
  const rows: DetailRow[] = [
    {
      label: 'Wi-Fi',
      value: radio.current
        ? { tone: 'good', text: restored ? 'On, a local change undone' : 'On' }
        : radio.failure
          ? { tone: 'bad', text: 'Not updated' }
          : { tone: 'busy', text: 'Updating…' },
    },
  ]
  if (radio.group_vlans != null) {
    const unsupported = caps?.group_vlans === 'unsupported'
    rows.push({ label: 'Groups on Wi-Fi', value: radio.group_vlans ? { tone: 'plain', text: 'Kept apart' } : { tone: unsupported ? 'plain' : 'bad', text: unsupported ? 'Not kept apart by this model' : 'Not kept apart' } })
  }
  if (radio.fast_handover === false) rows.push({ label: 'Fast roaming', value: { tone: 'plain', text: caps?.fast_handover === 'unsupported' ? 'Not on this model' : 'Off' } })
  return rows
}
