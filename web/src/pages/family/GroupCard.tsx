// One access group on the Family tab, as a card, grown from variant A of prototype/daily-phone-ui: its
// icon, its name and how many devices it has with its pause button right of them, and under them its
// access, as the appliance worked it out. A tap anywhere else on the card opens the group's sheet: the
// card's button stretches over the whole card, so a control of its own (such as the pause button) sits
// above it with `relative z-10` and takes its own taps.
import type { Group } from '../../api/client'
import { useOpenSheet } from '../../ui/sheets'
import { AccessLine } from '../../groups/access'
import { GroupPause } from '../../groups/GroupPause'
import { GroupSheet } from '../../groups/GroupSheet'
import { GroupIcon } from '../../groups/GroupIcon'
import { plural } from '../../ui/plural'

export function GroupCard({ group, devices }: { group: Group; devices: number }) {
  const openSheet = useOpenSheet()
  return (
    <div className="relative rounded-2xl bg-white p-4 shadow-sm has-[button:active]:bg-slate-50">
      <div className="flex items-center gap-3">
        <span className="text-4xl text-slate-600" aria-hidden="true">
          <GroupIcon id={group.id} />
        </span>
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
        <div className="relative z-10">
          <GroupPause group={group} />
        </div>
      </div>
      <div className="mt-2">
        <AccessLine group={group} />
      </div>
    </div>
  )
}
