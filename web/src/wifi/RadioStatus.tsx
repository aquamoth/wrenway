import type { Infrastructure } from '../api/client'

export function RadioStatus({ item }: { item: Infrastructure }) {
  if (item.spec.kind === 'appliance') return <p>Built-in Wi-Fi shares one network across groups.</p>
  const adoption = item.status.adoption
  if (adoption?.state !== 'adopted') return <p>Set Wi-Fi on this access point by hand, or adopt it.</p>
  const radio = adoption.radio
  if (!radio) return <p>Wi-Fi starts at Activate.</p>
  const caps = radio.capabilities
  return (
    <div role="status" className="space-y-1 text-sm">
      {radio.current
        ? <p className="text-emerald-700">Shared Wi-Fi running.</p>
        : <p className="text-orange-800">Updating Wi-Fi on this access point.</p>}
      {radio.restored && caps?.restores_hand_edits !== false && <p>Restored shared Wi-Fi after a local change.</p>}
      {radio.group_vlans === true && <p>Groups separated on Wi-Fi.</p>}
      {radio.group_vlans === false && (
        caps?.group_vlans === 'unsupported'
          ? <p className="text-slate-600">This model does not separate groups on Wi-Fi.</p>
          : <p className="text-orange-800">Groups are not separated on this access point.</p>
      )}
      {radio.fast_handover === false && (
        caps?.fast_handover === 'unsupported'
          ? <p className="text-slate-600">This model does not support fast roaming.</p>
          : <p className="text-slate-600">Fast roaming is off on this access point.</p>
      )}
    </div>
  )
}
