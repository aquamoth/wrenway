// The shared Wi-Fi on an access point's sheet: one line for how it is (radioLine.ts), then what it
// does with groups and roaming. The router starts it on an access point as the last step of its
// adoption, from Activate on; before Activate there is none yet. While it is offline, no line: the
// sheet says Offline already.
//
// The router's own card says what its built-in Wi-Fi does and doesn't do (builtInLine), and, while
// its radio refuses the household's Wi-Fi, what it refused: the router's anomaly (#273).
import type { Anomaly, Infrastructure, Schemas } from '../api/client'
import { Spinner } from '../ui/Spinner'
import { builtInLine, radioLine } from './radioLine'

export function RadioStatus({ item, builtIn, refused }: { item: Infrastructure; builtIn?: Schemas['BuiltInRadio'] | null; refused?: Anomaly }) {
  if (item.spec.kind === 'appliance') {
    return (
      <div role="status" className="space-y-1 text-sm">
        <p>{builtInLine(builtIn)}</p>
        {refused && <p className="text-orange-800">{refused.status.why}</p>}
      </div>
    )
  }
  const adoption = item.status.adoption
  if (adoption?.state !== 'adopted') return <p>Set Wi-Fi on this access point by hand, or adopt it.</p>
  if (!item.status.online) return null
  const radio = adoption.radio
  if (!radio) return <p>Wi-Fi starts at Activate.</p>
  const caps = radio.capabilities
  const line = radioLine(radio)
  return (
    <div role="status" className="space-y-1 text-sm">
      <p className={{ running: 'text-emerald-700', updating: 'text-slate-600', failed: 'text-orange-800' }[line.tone]}>
        {line.tone === 'updating' && <Spinner className="mr-2" />}
        {line.text}
      </p>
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
