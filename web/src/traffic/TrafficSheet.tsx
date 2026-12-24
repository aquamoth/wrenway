// The traffic of the whole home, a device or an access group in a bottom sheet (#386, #387): the live
// chart, and how much was used by the day, month and year. Opened by the Home tab's card, and by the
// Traffic row of a device's or a group's sheet (TrafficRow.tsx), which it slides up over.
import { useLive } from '../api/live'
import { useGroups } from '../groups/live'
import { BottomSheet } from '../ui/BottomSheet'
import { Section } from '../ui/Section'
import type { SheetProps } from '../ui/sheets'
import { DOWNLOAD, partsOf } from './groups'
import { LiveChart } from './LiveChart'
import type { UsageOf } from './sources'
import { UsageCards } from './UsageCards'

export function TrafficSheet({ of, open, onClose }: SheetProps & { of: UsageOf }) {
  const devices = useLive('devices')
  const groups = useGroups()
  const name = of.kind === 'home' ? undefined : of.kind === 'device' ? devices?.find((d) => d.id === of.id)?.spec.name : groups?.find((g) => g.id === of.id)?.spec.name
  // Gone meanwhile, as a device forgotten elsewhere.
  if (of.kind !== 'home' && name === undefined) return null
  const colour = of.kind === 'group' ? partsOf(groups ?? []).find((p) => p.key === of.id)?.colour : DOWNLOAD
  return (
    <BottomSheet open={open} onClose={onClose} label={name ? `${name}’s traffic` : 'Traffic'} wide>
      <h2 className="truncate px-1 text-xl font-semibold">{name ?? 'Traffic'}</h2>
      {name && <p className="px-1 text-sm text-slate-500">Traffic</p>}
      <Section title="Live">
        <div className="rounded-2xl bg-white p-4 shadow-sm">
          <LiveChart of={of} />
        </div>
      </Section>
      <Section title="Usage">
        <UsageCards of={of} name={name} colour={colour} />
      </Section>
    </BottomSheet>
  )
}
