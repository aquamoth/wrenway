import type { Infrastructure } from '../api/client'

export function RadioStatus({ item }: { item: Infrastructure }) {
  if (item.spec.kind === 'appliance') return <p>Built-in Wi-Fi uses group subnets only. Devices on the same link may reach each other directly.</p>
  const adoption = item.status.adoption
  if (adoption?.state !== 'adopted') return <p>Set the Wi-Fi on this access point by hand or adopt it.</p>
  const radio = adoption.radio
  if (!radio) return <p>Wi-Fi starts at Activate.</p>
  return (
    <div role="status" className="space-y-1 text-sm">
      {radio.current
        ? <p className="text-emerald-700">Shared Wi-Fi running</p>
        : <p className="text-orange-800">Waiting for the access point. It may still accept the old password. Wrenway will retry automatically.</p>}
      {radio.restored && <p>Wrenway restored the shared Wi-Fi after a local change.</p>}
      {radio.group_vlans === true && <p>Group VLANs configured</p>}
      {radio.group_vlans === false && <p className="text-orange-800">Groups use separate subnets only. Nearby devices may reach each other directly. Firmware with full wpad and VLAN support can improve separation.</p>}
    </div>
  )
}
