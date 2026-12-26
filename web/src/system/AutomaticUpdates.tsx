// The switch for whether the router, its plugins and the switches and access points it adopted (#416)
// update by themselves (docs/design/upgrades.md), on the Settings tab and on setup's last step; and the
// time of day they do (#475), which the Settings tab shows under it while it is on.
import { TimeField } from '../schedules/fields'
import { usePending } from '../ui/pending'
import { useSend } from '../ui/send'
import { Switch } from '../ui/Switch'
import { NIGHT, type FirmwareSpec } from './firmware'

const LABEL = 'Automatic updates'

type Props = { spec: FirmwareSpec; save: (change: Partial<FirmwareSpec>) => Promise<boolean> }

export function AutomaticUpdates({ spec, save }: Props) {
  const { hint } = useSend()
  const [on, step] = usePending(spec.automatic, (automatic) => save({ automatic }))
  return (
    <>
      <span className="min-w-0 flex-1 font-medium">{LABEL}</span>
      <Switch label={LABEL} on={on} has={spec.automatic} hint={hint} onChange={(on) => step(() => on)} />
    </>
  )
}

/** The time of day they update, by the router's time zone. */
export function UpdateTime({ spec, save }: Props) {
  const [time, step] = usePending(spec.time ?? NIGHT, (time) => save({ time }))
  return <TimeField label="Update at" value={time} save={(time) => step(() => time)} sends row />
}
