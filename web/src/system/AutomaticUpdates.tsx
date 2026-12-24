// The switch for whether the router, its plugins and the switches and access points it adopted (#416)
// update by themselves, at night
// (docs/design/upgrades.md), on the Settings tab and on setup's last step.
import { usePending } from '../ui/pending'
import { useSend } from '../ui/send'
import { Switch } from '../ui/Switch'
import type { FirmwareSpec } from './firmware'

const LABEL = 'Automatic updates'

export function AutomaticUpdates({ spec, save }: { spec: FirmwareSpec; save: (change: Partial<FirmwareSpec>) => Promise<boolean> }) {
  const { hint } = useSend()
  const [on, step] = usePending(spec.automatic, (automatic) => save({ automatic }))
  return (
    <>
      <span className="min-w-0 flex-1 font-medium">{LABEL}</span>
      <Switch label={LABEL} on={on} has={spec.automatic} hint={hint} onChange={(on) => step(() => on)} />
    </>
  )
}
