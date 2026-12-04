// One switch or access point in a bottom sheet, grown from `UnitSheet` on
// prototype/first-boot-journey: its icon and its name as an inline field, then what to do with it.
// Nothing is adoptable in this build, so each is set up by hand from its own settings page, every
// step it needs listed first, VLANs and RADIUS included (HandSetupSteps, #158), checked by the router
// (it reads it over SNMP), and then trusted, which makes it Reported; the sheet stays open, showing it
// trusted.
// Any of them can be sent to the Black hole instead, and taken out again, through its access group.
// Under that, its anomalies with Accept (ItemAnomalies), a reported one's hand-setup steps, which open
// a sheet of their own (HandSetupSheet), its links (ItemLinks), and what the router knows of it: its
// address is where its own settings page is. Last in its action bar, Forget this switch (or access
// point), which asks again in place before it forgets it (#163), with its links.
//
// The router itself and an inferred switch are items of infrastructure too, worked out by the
// appliance rather than set up by hand, so their sheet has only their name, their links, and for an
// inferred switch what it may be and the anomaly on the port it is on; the router's has a row that shows the Settings tab (`onSettings`).
//
// State lives in the controls: while the check runs its button says so, and a check that failed says
// so in the button's own label. The sheet reads the item live by id, so it follows the appliance.
import { useState } from 'react'
import { api, MAX_NAME, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import type { SheetProps } from '../ui/sheets'
import type { Action } from '../ui/ActionBar'
import { BottomSheet, SLIDE_AWAY } from '../ui/BottomSheet'
import { useOpenSheet } from '../ui/sheets'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { ICON, isSetUpByHand } from './InfrastructureRow'
import { HandSetupSheet, HandSetupSteps } from './HandSetupSheet'
import { ItemAnomalies } from './ItemAnomalies'
import { ItemLinks } from './ItemLinks'

/** Changes what is set for it; resolves `false` when the appliance refused. */
async function change(item: Infrastructure, spec: Schemas['InfrastructureSpecPatch']): Promise<boolean> {
  // A control that makes the change at once has no room for the appliance's words; the name's field
  // shows a refusal itself.
  const { refusal } = await write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec } }), spec.name === undefined ? {} : IN_PLACE)
  return !refusal
}

export function InfrastructureSheet({ id, open, onClose, onSettings }: SheetProps & { id: string; onSettings?: () => void }) {
  const item = useLive('infrastructure')?.find((i) => i.id === id)
  const [checking, setChecking] = useState(false)
  const [forgetting, setForgetting] = useState(false)
  const openSheet = useOpenSheet()
  if (!item) return null
  if (!isSetUpByHand(item)) return <WorkedOutSheet item={item} open={open} onClose={onClose} onSettings={onSettings} />

  const what = item.spec.kind === 'access_point' ? 'access point' : 'switch'
  const check = async () => {
    setChecking(true)
    await write(api.POST('/api/v1/infrastructure/{id}/check', { params: { path: { id: item.id } } }))
    setChecking(false)
  }
  const done: Action = { label: 'Done', primary: true, leaves: true }
  const hole: Action = { label: 'Move to the Black hole', onClick: () => change(item, { group: 'black_hole' }) }

  let body
  let actions: Action[]
  if (item.spec.group === 'black_hole') {
    body = <p className="text-slate-600">In the Black hole. It seems online, but everything it sends is logged and dropped.</p>
    actions = [done, { label: 'Take it out of the Black hole', onClick: () => change(item, { group: 'untrusted' }) }]
  } else if (item.spec.trusted) {
    body = <p className="text-slate-600">Trusted. The router shows it and reports its problems, but can't change its settings: change them by hand, from its own settings page.</p>
    actions = [done, hole]
  } else {
    // Every step it needs, all set up by hand before it is trusted (#158), then the check and Trust.
    const passed = item.status.check === 'passed'
    body = (
      <>
        <p className="text-slate-600">The router can't manage this {what}. Set it up by hand from its own settings page:</p>
        <HandSetupSteps item={item} className="mt-3" />
        {passed && (
          <>
            <p className="mt-4 flex gap-3"><span className="text-emerald-600" aria-hidden="true">✓</span>The router can read it over SNMP</p>
            <p className="mt-3 text-slate-600">Trust it to make it part of your network. The router shows it and reports its problems, but can't change its settings.</p>
          </>
        )}
      </>
    )
    if (passed) {
      // Trust stays: the sheet goes on to show it trusted.
      actions = [{ label: 'Trust', primary: true, onClick: () => change(item, { trusted: true }) }, hole]
    } else {
      const label = checking ? 'Checking…' : item.status.check === 'failed' ? "Check again · it didn't answer" : 'Check its settings'
      actions = [{ label, primary: true, disabled: checking, onClick: check }, hole]
    }
  }
  const forget: Action = { label: `Forget this ${what}`, local: true, onClick: () => setForgetting(true) }
  actions = forgetting
    ? [
        { label: 'Keep it', local: true, onClick: () => setForgetting(false) },
        { label: `Forget ${item.spec.name}`, primary: true, leaves: true, onClick: () => write(api.DELETE('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } } })) },
      ]
    : [...actions, forget]

  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name} actions={actions}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{ICON[item.spec.kind]}</span>
        <InlineField label="Name" value={item.spec.name} save={(name) => change(item, { name })} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
      <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">{body}</div>
      <ItemAnomalies item={item} />
      {item.spec.trusted && item.status.hand_setup && (
        <button type="button" onClick={() => openSheet((sheet) => <HandSetupSheet id={item.id} {...sheet} />)} className={`mt-4 ${ROW}`}>
          <span className="min-w-0 flex-1 font-medium">Hand-setup steps</span>
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      )}
      <ItemLinks item={item} />
      <Details item={item} />
    </BottomSheet>
  )
}

/** The router, or an inferred switch: its name, what it may be, and its links. */
function WorkedOutSheet({ item, open, onClose, onSettings }: SheetProps & { item: Infrastructure; onSettings?: () => void }) {
  const settings = () => {
    onClose()
    if (onSettings) setTimeout(onSettings, SLIDE_AWAY)
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{ICON[item.spec.kind]}</span>
        <h2 className="min-w-0 flex-1 truncate text-xl font-bold">{item.spec.name}</h2>
      </div>
      {item.spec.kind === 'inferred_switch' && (
        <p className="mt-4 rounded-2xl bg-white p-4 text-slate-600 shadow-sm">Several devices answer behind this port, and nothing there says what it is: an unmanaged switch, or a computer running virtual machines. Its devices are kept apart by address only.</p>
      )}
      <ItemAnomalies item={item} />
      <ItemLinks item={item} />
      {onSettings && (
        <button type="button" onClick={settings} className={`mt-6 ${ROW}`}>
          <span className="min-w-0 flex-1 font-medium">Settings</span>
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      )}
    </BottomSheet>
  )
}

/** What the router knows of it. */
function Details({ item }: { item: Infrastructure }) {
  const rows: [string, string][] = [
    ['Model', item.status.model ?? '—'],
    ['Address', item.status.ip_address ?? '—'],
    ['Hardware address', item.status.hardware_address ?? '—'],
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

/** A row that opens a sheet of its own. */
const ROW = 'flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 text-left shadow-sm active:bg-slate-50'
