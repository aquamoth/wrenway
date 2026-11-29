// One switch or access point in a bottom sheet, grown from the unit sheet on
// prototype/first-boot-journey: its icon and its name as an inline field, then what to do with it.
// Nothing is adoptable in this build, so each is set up by hand from its own settings page (the
// steps), checked by the router (it reads it over SNMP), and then trusted, which makes it Reported.
// Any of them can be sent to the Black hole instead, and taken out again, through its access group.
// Under that, what the router knows of it: its address is where its own settings page is.
//
// State lives in the controls: while the check runs its button says so, and a check that failed says
// so in the button's own label. The sheet reads the item live by id, so it follows the appliance.
import { useState } from 'react'
import { api, MAX_NAME, type Infrastructure } from '../api/client'
import { useLive } from '../api/live'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { InlineField } from '../ui/InlineField'
import { refuse } from '../ui/Refusal'
import { Section } from '../ui/Section'
import { ICON } from './InfrastructureRow'

type Spec = { name?: string; group?: string; trusted?: boolean }

/** Changes what is set for it; resolves `false`, with the appliance's words on screen, when it refused. */
async function change(item: Infrastructure, spec: Spec): Promise<boolean> {
  const { error } = await api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec } })
  if (error) refuse(error.message)
  return !error
}

/** Renames it; resolves `false` when the appliance refused, which the field itself shows. */
async function rename(item: Infrastructure, name: string): Promise<boolean> {
  const { error } = await api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec: { name } } })
  return !error
}

export function InfrastructureSheet({ id, open, onClose }: { id: string; open: boolean; onClose: () => void }) {
  const item = useLive('infrastructure')?.find((i) => i.id === id)
  const [checking, setChecking] = useState(false)
  if (!item) return null

  const what = item.spec.kind === 'access_point' ? 'access point' : 'switch'
  const check = async () => {
    setChecking(true)
    const { error } = await api.POST('/api/v1/infrastructure/{id}/check', { params: { path: { id: item.id } } })
    setChecking(false)
    if (error) refuse(error.message)
  }
  const done: Action = { label: 'Done', primary: true, leaves: true }
  const hole: Action = { label: 'Move to the Black hole', onClick: () => void change(item, { group: 'black_hole' }) }

  let body
  let actions: Action[]
  if (item.spec.group === 'black_hole') {
    body = <p className="text-slate-600">In the Black hole. It seems online, but everything it sends is logged and dropped.</p>
    actions = [done, { label: 'Take it out of the Black hole', onClick: () => void change(item, { group: 'untrusted' }) }]
  } else if (item.spec.trusted) {
    body = <p className="text-slate-600">Trusted. The router shows it and reports its problems, but can't change its settings: change them by hand, from its own settings page.</p>
    actions = [done, hole]
  } else if (item.status.check === 'passed') {
    body = (
      <>
        <p className="flex gap-3"><span className="text-emerald-600" aria-hidden="true">✓</span>The router can read it over SNMP</p>
        <p className="mt-3 text-slate-600">Trust it to make it part of your network. The router shows it and reports its problems, but can't change its settings.</p>
      </>
    )
    actions = [{ label: 'Trust', primary: true, leaves: true, onClick: () => void change(item, { trusted: true }) }, hole]
  } else {
    body = (
      <>
        <p className="text-slate-600">The router can't manage this {what}. Set it up by hand from its own settings page:</p>
        <ol className="mt-2 list-decimal space-y-1 pl-5">
          <li>Give it a fixed address, or leave it on DHCP.</li>
          <li>Turn on SNMP v2c, read-only, with the community <code className="font-mono">public</code>.</li>
          <li>Then check it from here.</li>
        </ol>
      </>
    )
    const label = checking ? 'Checking…' : item.status.check === 'failed' ? "Check again · it didn't answer" : 'Check its settings'
    actions = [{ label, primary: true, disabled: checking, onClick: () => void check() }, hole]
  }

  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name} actions={actions}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{ICON[item.spec.kind]}</span>
        <InlineField label="Name" value={item.spec.name} save={(name) => rename(item, name)} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
      <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">{body}</div>
      <Details item={item} />
    </BottomSheet>
  )
}

/** What the router knows of it. */
function Details({ item }: { item: Infrastructure }) {
  const rows: [string, string][] = [
    ['Model', item.status.model ?? '—'],
    ['Address', item.status.ip_address],
    ['Hardware address', item.status.hardware_address],
  ]
  return (
    <Section title="Details">
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </Section>
  )
}
