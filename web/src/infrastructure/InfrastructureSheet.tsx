// One switch or access point in a bottom sheet, grown from `UnitSheet` on
// prototype/first-boot-journey: its disc as the map draws it, greyed while nobody trusted it (#176),
// and its name as an inline field, then what to do with it.
// A factory-fresh switch the router can adopt (a GS1900, #205) offers Adopt above its hand-setup steps
// (Adoption), and shows the adoption's steps while it runs, then the admin password it got; any other is
// set up by hand from its own settings page. One
// reached by cable is trusted from the moment the router finds it (#203): its sheet shows its steps at
// once, and the bar at its foot offers Open settings, its own settings page in a new tab, beside Check
// settings (TrustBar). One reached over Wi-Fi, an extender or one behind it, waits for the owner's
// Trust, then the hand setup, then the check that confirms it (#170): Trust takes Open settings'
// place, and the buttons never move. Until it is trusted the sheet shows no steps, only that they
// follow once it is (#191): the last of them moves its management onto the Infrastructure VLAN, which
// its way up carries only once it is trusted, so a switch set up first is cut off; the appliance
// offers none before either. Trusted, until the check has passed the sheet lists every step it needs
// between them, VLANs and RADIUS included (HandSetupSteps). Once it has, the steps are a row that
// opens a sheet of their own (HandSetupSheet).
// Any of them can be sent to the Black hole instead, and taken out again, through its access group.
// One with more than one port for a cable shows its port panel first, right under its name (PortPanel,
// #172), so a cable followed to it shows the port it arrives on. Under the rest, its anomalies
// (ItemAnomalies) and what the router knows of it: its address, with the copy icon, is where its own
// settings page is. One with a single port, such as most access points (#173), reads like a device's
// instead: "Connected to" the item and port its cable leads to, a link that follows the cable on the map (`follow`, which
// only the Network tab hands it), the speed it runs at and whether it is online; an extender's (#174), the
// access point whose Wi-Fi it joined, "over Wi-Fi", and the signal that one hears it at. An access
// point's sheet lists its Wi-Fi clients under that (WifiClients), extenders among them. Last in its action bar, Forget this switch (or access
// point), which asks in a confirmation dialog before it forgets it, with its links (#163, #178,
// devices/ForgetDialog.tsx).
//
// The router itself and an inferred switch are items of infrastructure too, worked out by the
// appliance rather than set up by hand, so their sheet has only their name, the router's port panel or
// an inferred switch's links, and for an inferred switch what it may be and the anomaly on the port it
// is on; the router's has its address, with the copy icon, and a row that shows the Settings tab
// (`onSettings`).
//
// On the Network tab a name at the other end of a cable follows it (`follow`, ./follow.ts), and the
// panel opens on the port it arrived on (`port`).
//
// State lives in the controls. The sheet reads the item live by id, so it follows the appliance.
import { useState, type ReactNode } from 'react'
import { api, MAX_NAME, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import type { SheetProps } from '../ui/sheets'
import type { Action } from '../ui/ActionBar'
import { BottomSheet, SLIDE_AWAY } from '../ui/BottomSheet'
import { useOpenSheet } from '../ui/sheets'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import type { Follow } from './follow'
import { isSetUpByHand } from './InfrastructureRow'
import { HubDisc } from '../pages/network/art'
import { itemNode } from '../pages/network/tree'
import { Adoption } from './Adoption'
import { HandSetupSheet, HandSetupSteps } from './HandSetupSheet'
import { ItemAnomalies } from './ItemAnomalies'
import { FollowLink } from './FollowLink'
import { ItemLinks, speedText } from './ItemLinks'
import { hasPanel } from './ports'
import { PortPanel } from './PortPanel'
import { waitsFor } from './trust'
import { TrustBar } from './TrustBar'
import { onePort, connectedTo } from './connectedTo'
import { WifiClients } from './WifiClients'
import { Signal } from '../devices/Signal'
import { ForgetDialog } from '../devices/ForgetDialog'
import { Address } from '../ui/CopyButton'

/** Changes what is set for it; resolves `false` when the appliance refused. */
async function change(item: Infrastructure, spec: Schemas['InfrastructureSpecPatch']): Promise<boolean> {
  // A control that makes the change at once has no room for the appliance's words; the name's field
  // shows a refusal itself.
  const { refusal } = await write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec } }), spec.name === undefined ? {} : IN_PLACE)
  return !refusal
}

export function InfrastructureSheet({ id, open, onClose, onSettings, port, follow }: SheetProps & { id: string; onSettings?: () => void; port?: number; follow?: Follow }) {
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const item = infrastructure?.find((i) => i.id === id)
  const [forgetting, setForgetting] = useState(false)
  const openSheet = useOpenSheet()
  if (!item) return null
  if (!isSetUpByHand(item)) return <WorkedOutSheet item={item} open={open} onClose={onClose} onSettings={onSettings} port={port} follow={follow} />

  const what = item.spec.kind === 'access_point' ? 'access point' : 'switch'
  // Its hand-setup steps show once it is trusted (#191), and fold into a row once a check has passed since.
  const trusted = !!item.spec.trusted
  const confirmed = trusted && item.status.check === 'passed'
  const holed = item.spec.black_hole === true
  // Adopted, or being adopted: the router sets it up, so the hand-setup line and steps give way.
  const adoption = item.status.adoption?.state
  const byRouter = adoption === 'adopting' || adoption === 'adopted'

  let actions: Action[] = holed
    ? [{ label: 'Done', primary: true, leaves: true }, { label: 'Take it out of the Black hole', onClick: () => change(item, { black_hole: false }) }]
    : [{ label: 'Move to the Black hole', onClick: () => change(item, { black_hole: true }) }]
  actions = [...actions, { label: `Forget this ${what}`, local: true, onClick: () => setForgetting(true) }]
  // Out of the Black hole, Trust and Check settings, pinned above the rest.
  const bar = holed ? undefined : <TrustBar item={item} blocker={waitsFor(item, infrastructure ?? [], links ?? [])} />

  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name} actions={actions} bar={bar}>
      <div className="flex items-center gap-3">
        <Disc item={item} />
        <InlineField label="Name" value={item.spec.name} save={(name) => change(item, { name })} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
      {hasPanel(item) && <PortPanel item={item} initial={port} follow={follow} />}
      {!holed && <Adoption item={item} />}
      {(holed || !byRouter) && (
        <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
          {holed ? (
            <p className="text-slate-600">In the Black hole. It seems online, but everything it sends, and everything through it, is logged and dropped.</p>
          ) : (
            <>
              <p className="text-slate-600">
                {adoption === 'offered' || adoption === 'needs_factory_reset' ? 'Or set it up by hand, from its own settings page.' : `The router can't change this ${what}'s settings: set it up by hand, from its own settings page.`}
                {!trusted && ' Trust it first: its hand-setup steps follow.'}
              </p>
              {trusted && !confirmed && <HandSetupSteps item={item} className="mt-3" />}
            </>
          )}
        </div>
      )}
      <ItemAnomalies item={item} />
      {confirmed && !holed && item.status.hand_setup && (
        <button type="button" onClick={() => openSheet((sheet) => <HandSetupSheet id={item.id} {...sheet} />)} className={`mt-4 ${ROW}`}>
          <span className="min-w-0 flex-1 font-medium">Hand-setup steps</span>
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      )}
      <Details item={item} follow={follow} />
      {item.spec.kind === 'access_point' && <WifiClients id={item.id} follow={follow} />}
      <ForgetDialog kind={item.spec.kind === 'access_point' ? 'access_point' : 'switch'} id={item.id} name={item.spec.name} open={open && forgetting} onCancel={() => setForgetting(false)} onCloseSheet={onClose} />
    </BottomSheet>
  )
}

/** The router, or an inferred switch: its name, what it may be, and its links. */
function WorkedOutSheet({ item, open, onClose, onSettings, port, follow }: SheetProps & { item: Infrastructure; onSettings?: () => void; port?: number; follow?: Follow }) {
  const settings = () => {
    onClose()
    if (onSettings) setTimeout(onSettings, SLIDE_AWAY)
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name}>
      <div className="flex items-center gap-3">
        <Disc item={item} />
        <h2 className="min-w-0 flex-1 truncate text-xl font-bold">{item.spec.name}</h2>
      </div>
      {hasPanel(item) && <PortPanel item={item} initial={port} follow={follow} />}
      {item.spec.kind === 'inferred_switch' && (
        <p className="mt-4 rounded-2xl bg-white p-4 text-slate-600 shadow-sm">Several devices answer behind this port, and nothing there says what it is: an unmanaged switch, or a computer running virtual machines. Its devices are kept apart by address only.</p>
      )}
      <ItemAnomalies item={item} />
      {!hasPanel(item) && <ItemLinks item={item} follow={follow} />}
      {item.spec.kind === 'appliance' && item.status.ip_address && (
        <Section title="Details">
          <div className="flex justify-between gap-4 rounded-2xl bg-white px-4 py-3 text-sm shadow-sm">
            <span className="text-slate-500">Address</span>
            <span className="min-w-0 font-medium">
              <Address address={item.status.ip_address} />
            </span>
          </div>
        </Section>
      )}
      {onSettings && (
        <button type="button" onClick={settings} className={`mt-6 ${ROW}`}>
          <span className="min-w-0 flex-1 font-medium">Settings</span>
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      )}
    </BottomSheet>
  )
}

/** What the router knows of it: with a single port, first where that leads, as a device's sheet says it. */
function Details({ item, follow }: { item: Infrastructure; follow?: Follow }) {
  const infrastructure = useLive('infrastructure') ?? []
  const links = useLive('links') ?? []
  const single = onePort(item)
  const up = single ? connectedTo(item.id, links) : undefined
  const rows: [string, ReactNode][] = []
  if (up) {
    const name = infrastructure.find((i) => i.id === up.item)?.spec.name ?? up.item
    const to = (
      <FollowLink to={{ kind: 'item', id: up.item, port: up.port }} follow={follow}>
        {name}
      </FollowLink>
    )
    rows.push(['Connected to', up.wifi ? <>{to}, over Wi-Fi</> : up.port ? <>{to}, port {up.port}</> : to])
    if (up.speed) rows.push(['Speed', speedText(up.speed)])
    if (up.signal !== undefined && item.status.online) rows.push(['Signal', <Signal dbm={up.signal} />])
  }
  if (single) rows.push(['State', item.status.online ? 'Online' : 'Offline'])
  rows.push(['Model', item.status.model ?? '—'], ['Address', item.status.ip_address ? <Address address={item.status.ip_address} /> : '—'], ['Hardware address', item.status.hardware_address ?? '—'])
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

/** What each item is, as its disc says it. */
const KIND = { appliance: 'Router', switch: 'Switch', access_point: 'Access point', inferred_switch: 'Inferred switch' } satisfies Record<Infrastructure['spec']['kind'], string>

/** The map's disc for it, beside its name (#176), greyed while nobody trusted it, as on the map. */
function Disc({ item }: { item: Infrastructure }) {
  const anomalies = useLive('anomalies') ?? []
  const untrusted = item.spec.trusted === false
  return <HubDisc node={itemNode(item, anomalies)} label={untrusted ? `${KIND[item.spec.kind]}, not trusted yet` : KIND[item.spec.kind]} greyed={untrusted} />
}
