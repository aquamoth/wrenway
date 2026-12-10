// A new access group of the owner's own, in a bottom sheet, opened by "+ New group" on the Family tab:
// its name, and Create, the sheet's one primary action, which says what it still needs while it can't
// be used. The appliance picks its id, its subnet and its VLAN. The sheet closes once the appliance
// has made the group; should it refuse (a name another group has), the sheet stays, with the reason
// in Create's label. Dismissing the sheet drops the group.
import { useEffect, useState } from 'react'
import { api, isUnreachable, MAX_NAME } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import { BottomSheet } from '../ui/BottomSheet'
import type { SheetProps } from '../ui/sheets'
import { Section } from '../ui/Section'

export function NewGroupSheet({ open, onClose }: SheetProps) {
  const [name, setName] = useState('')
  const [refused, setRefused] = useState<string | null>(null)
  // A new name makes the last refusal old news.
  useEffect(() => setRefused(null), [name])
  const needs = !name.trim() ? 'a name' : null
  const create = async () => {
    // The client's words for a request that didn't get through say nothing about the group: they go
    // over the screen, not into Create.
    const { refusal } = await write(api.POST('/api/v1/groups', { body: { spec: { name: name.trim() } } }), IN_PLACE)
    if (!refusal) onClose()
    else if (!isUnreachable(refusal)) setRefused(refusal.message)
  }
  const label = needs ? `Create · needs ${needs}` : refused ? `Create · ${refused}` : 'Create'
  return (
    <BottomSheet open={open} onClose={onClose} label="New group" actions={[{ label, primary: true, disabled: !!needs, onClick: create }]}>
      <h2 className="px-1 text-xl font-semibold">New group</h2>
      <Section title="Name">
        <div className="rounded-xl bg-white px-3 shadow-sm ring-2 ring-transparent focus-within:ring-blue-500">
          <input
            aria-label="Name"
            value={name}
            placeholder="Kids"
            maxLength={MAX_NAME}
            autoComplete="off"
            onChange={(e) => setName(e.target.value)}
            className="min-h-12 w-full bg-transparent text-base outline-none"
          />
        </div>
      </Section>
    </BottomSheet>
  )
}
