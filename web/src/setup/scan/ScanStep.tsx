// The step for the switches and access points (#168): there is no scan. Whatever the router hears on
// the network shows up by itself, and the router asks each new one over SNMP what it is, so the
// switches and access points heard so far are listed here, live, as they come. Nothing is adoptable
// in this build, so each is set up by hand: its row opens its bottom sheet, with the steps, the
// router's check and Trust, or the Black hole. The step's final look waits on the #161 prototype.
import { useLive } from '../../api/live'
import { isShown } from '../../devices/shown'
import { InfrastructureRow, isSetUpByHand } from '../../infrastructure/InfrastructureRow'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import { useOpenSheet } from '../../ui/sheets'
import { StepActions, type StepProps } from '../step'

export function ScanStep({ next }: StepProps) {
  // The router itself and the inferred switches are infrastructure too, but nobody sets them up; one
  // nobody trusted that is offline is hidden (devices/shown.ts).
  const found = useLive('infrastructure')?.filter((i) => isSetUpByHand(i) && isShown(i))
  const openSheet = useOpenSheet()

  return (
    <div>
      {found && found.length > 0 ? (
        <div className="divide-y divide-slate-200">
          {found.map((item) => <InfrastructureRow key={item.id} item={item} onOpen={() => openSheet((sheet) => <InfrastructureSheet id={item.id} {...sheet} />)} />)}
        </div>
      ) : (
        <p className="text-center text-slate-600">Switches and access points connected to your network appear here.</p>
      )}
      <StepActions actions={[{ label: 'Next', primary: true, leaves: true, onClick: next }]} />
    </div>
  )
}
