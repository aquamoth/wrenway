// One access group on the Family tab, as a card, grown from variant A of prototype/daily-phone-ui: its
// icon, its name and how many devices it has, and under them its access, as the appliance worked it
// out. A tap anywhere on the card opens the group's sheet: the card's button stretches over the whole
// card, so a control of its own (such as a pause button, right of the name) sits above it with
// `relative z-10` and takes its own taps.
import type { Group } from '../../api/client'
import { useOpenSheet } from '../../daily/sheets'
import { AccessLine } from '../../groups/access'
import { GroupSheet } from '../../groups/GroupSheet'
import { lookOf } from '../../groups/look'
import { plural } from '../../ui/plural'

export function GroupCard({ group, devices }: { group: Group; devices: number }) {
  const openSheet = useOpenSheet()
  return (
    <div className="relative rounded-2xl bg-white p-4 shadow-sm has-[button:active]:bg-slate-50">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{lookOf(group.id).icon}</span>
        <button
          type="button"
          onClick={() => openSheet((sheet) => <GroupSheet id={group.id} {...sheet} />)}
          className="min-w-0 flex-1 text-left after:absolute after:inset-0 after:rounded-2xl"
        >
          <span className="block truncate font-semibold">{group.spec.name}</span>
          <span className="block text-xs text-slate-500">
            {plural(devices, 'device')}
          </span>
        </button>
      </div>
      <div className="mt-2">
        <AccessLine group={group} />
      </div>
    </div>
  )
}
