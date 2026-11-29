// The scan step, grown from the scan page on prototype/first-boot-journey: Scan, or Skip. A scan is
// a job of the appliance's; the switches and access points it finds appear as they are found, and
// the button that started it says how far it has come instead of a line of its own. Once a scan has
// run, Next goes on and Scan again looks again, for anything connected since. Nothing is adoptable in
// this build, so every switch and access point found is set up by hand, from its bottom sheet (a
// later slice).
import { useLive } from '../../api/live'
import { InfrastructureRow } from '../../infrastructure/InfrastructureRow'
import { scanAction, useScan } from '../../infrastructure/scan'
import type { Action } from '../../ui/ActionBar'
import { StepActions, type StepProps } from '../step'

export function ScanStep({ next }: StepProps) {
  const found = useLive('infrastructure')
  const scan = useScan()
  const done = scan.latest?.status.state === 'done'
  // A scan has run since the appliance started, or one found something before it restarted.
  const scanned = done || (found?.length ?? 0) > 0

  const actions: Action[] = scanned
    ? [{ label: 'Next', primary: true, leaves: true, onClick: () => void next() }, scanAction(scan, 'Scan again')]
    : [scanAction(scan, 'Scan', true), { label: 'Skip', leaves: true, onClick: () => void next() }]

  return (
    <div>
      {found && found.length > 0 ? (
        <div className="divide-y divide-slate-200">
          {found.map((item) => <InfrastructureRow key={item.id} item={item} />)}
        </div>
      ) : done ? (
        <p className="text-center text-slate-500">No switches or access points found.</p>
      ) : (
        <p className="text-center text-slate-600">Look for everything connected to your network, including switches and access points.</p>
      )}
      <StepActions actions={actions} />
    </div>
  )
}
