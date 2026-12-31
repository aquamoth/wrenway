// One switch or access point in a bottom sheet, grown from `UnitSheet` on
// prototype/first-boot-journey: its disc as the map draws it, greyed while nobody trusted it (#176),
// and its name as an inline field. Under them, in the same order whatever state it is in (#364):
//
// 1. Its port panel, where it has more than one port for a cable (PortPanel, #172), so a cable
//    followed to it shows the port it arrives on.
// 2. What needs attention, if anything does: before Activate, that it hands out addresses on the LAN
//    (#318); why its adoption, its ports, its Wi-Fi or its upgrade failed; and its faults
//    (ItemAnomalies).
// 3. Its details (Details): how it is set up, where it is, and the user and the admin password it
//    takes, once the router adopted it.
// 4. Its speed test (speed/Speed.tsx, #417), once the router trusts it: what it measured, or that its
//    model can't be.
// 5. The limitations the household may live with, each until it is accepted.
// 6. An access point's Wi-Fi clients (WifiClients), extenders among them.
//
// Where it is in getting set up (`stageOf`) decides what is at its foot, and nothing there is for
// another state:
//
// - **Not trusted**, one found from Activate on (#487), one reached over Wi-Fi (#170) or one the owner
//   untrusted (#208): Trust.
// - **Offered** for adoption, or waiting to be: Adopt (Adopt.tsx), or Set up by hand, the steps in a
//   sheet of their own (HandSetupSheet). While it is adopted, how far that is, and nothing else. Once
//   that failed, Try again where the router can.
// - **By hand**, as the router can't adopt it, or not without a factory reset: Set up by hand, until a
//   check has passed; then its steps stay within reach.
// - **Adopted**: Un-adopt alone, which asks first. The router is in control of it, so it is neither to
//   be untrusted nor sent to the Black hole. A check that failed on one whose ports the router doesn't
//   keep itself is made again here, and newer firmware is installed from here (Upgrade.tsx, #416).
//   While it is upgraded, how far that is, and nothing else.
// - **Un-adopted**: Adopt again, as it is, or its hand-setup steps.
// - **In the Black hole**: the way out.
//
// Any the router isn't in control of can be sent to the Black hole, and untrusted while it is
// trusted. Both are risky, so the core opens the confirm window. It has no Forget: one forgotten
// online is heard again at once, and one untrusted offline is hidden (devices/shown.ts).
//
// The router itself and an inferred switch are items of infrastructure too, worked out by the
// appliance rather than set up by anyone, so their sheet has only their name, the router's port panel
// or an inferred switch's links, the anomalies, and their details; the router's has the speed test of the
// internet, a row that opens the Internet's sheet, the way to it while the map draws no Internet (#507), and
// one that shows the Settings tab (`onSettings`).
//
// On the Network tab a name at the other end of a cable follows it (`follow`, ./follow.ts), and the
// panel opens on the port it arrived on (`port`).
//
// State lives in the controls. The sheet reads the item live by id, so it follows the appliance.
import { useState, type ReactNode } from 'react'
import { api, MAX_NAME, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import type { Action } from '../ui/ActionBar'
import { BottomSheet, SLIDE_AWAY } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { InlineField } from '../ui/InlineField'
import type { Follow } from './follow'
import { isSetUpByHand } from './InfrastructureRow'
import { HubDisc } from '../pages/network/art'
import { itemNode } from '../pages/network/tree'
import { INTERNET } from '../speed/line'
import { SpeedSection } from '../speed/Speed'
import { radioLine, UNUSABLE } from '../wifi/radioLine'
import { useSystem } from '../system/install'
import { Adopt, Adopting } from './Adopt'
import { CheckSettings } from './CheckSettings'
import { DetailList, Details } from './Details'
import { installable } from './details'
import { HandSetupSheet } from './HandSetupSheet'
import { isLimitation, isNotSetUp, ItemAnomalies } from './ItemAnomalies'
import { ItemLinks } from './ItemLinks'
import { hasPanel } from './ports'
import { PortPanel } from './PortPanel'
import { portsLine } from './portsLine'
import { adoptedCheckFailed, isBeforeSetUp, stageOf } from './stage'
import { Trust } from './Trust'
import { Upgrade, useNewerFirmware } from './Upgrade'
import { WifiClients } from './WifiClients'
import { Address } from '../ui/CopyButton'
import { cx } from '../ui/cx'
import { internetState } from '../wan/internet'
import { InternetSheet } from '../wan/InternetSheet'

/** Changes what is set for it; resolves `false` when the appliance refused. */
async function change(item: Infrastructure, spec: Schemas['InfrastructureSpecPatch']): Promise<boolean> {
  // A control that makes the change at once has no room for the appliance's words; the name's field
  // shows a refusal itself.
  const { refusal } = await write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec } }), spec.name === undefined ? {} : IN_PLACE)
  return !refusal
}

export function InfrastructureSheet({ id, open, onClose, onSettings, port, follow }: SheetProps & { id: string; onSettings?: () => void; port?: number; follow?: Follow }) {
  const infrastructure = useLive('infrastructure')
  const [unadopting, setUnadopting] = useState(false)
  const openSheet = useOpenSheet()
  const item = infrastructure?.find((i) => i.id === id)
  useNewerFirmware(id, open && item?.status.adoption?.state === 'adopted')
  if (!item) return null
  if (!isSetUpByHand(item)) return <WorkedOutSheet item={item} open={open} onClose={onClose} onSettings={onSettings} port={port} follow={follow} />

  const steps = () => openSheet((sheet) => <HandSetupSheet id={item.id} {...sheet} />)
  const { bar, actions } = foot(item, {
    blocker: infrastructure?.find((i) => i.id === item.status.waits_for),
    steps,
    unadopt: () => setUnadopting(true),
  })
  const stage = stageOf(item)

  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name} actions={actions.length ? actions : undefined} bar={bar}>
      <div className="flex items-center gap-3">
        <Disc item={item} />
        <InlineField label="Name" value={item.spec.name} save={(name) => change(item, { name })} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
      {hasPanel(item) && <PortPanel item={item} initial={port} follow={follow} beforeSetUp={isBeforeSetUp(stage)} />}
      <Attention item={item} />
      <ItemAnomalies item={item} show={(a) => !isLimitation(a) && !(isBeforeSetUp(stage) && isNotSetUp(a))} />
      <Details item={item} follow={follow} />
      <SpeedSection id={item.id} />
      <ItemAnomalies item={item} show={isLimitation} />
      {item.spec.kind === 'access_point' && <WifiClients id={item.id} follow={follow} />}
      <ConfirmDialog
        open={open && unadopting && stage === 'adopted'}
        title={`Un-adopt ${item.spec.name}?`}
        action="Un-adopt"
        onConfirm={async () => {
          await change(item, { adopted: false })
          setUnadopting(false)
        }}
        onCancel={() => setUnadopting(false)}
      >
        <p>The router stops setting it up. Its settings and its admin password stay as they are.</p>
      </ConfirmDialog>
    </BottomSheet>
  )
}

/** What is at the foot of `item`'s sheet, where it is in getting set up: the control for the next step, and the actions under it. */
function foot(item: Infrastructure, { blocker, steps, unadopt }: { blocker?: Infrastructure; steps: () => void; unadopt: () => void }): { bar?: ReactNode; actions: Action[] } {
  const holed: Action = { label: 'Move to the Black hole', half: true, onClick: () => change(item, { black_hole: true }) }
  const keepOut: Action[] = [holed, { label: 'Untrust', half: true, onClick: () => change(item, { trusted: false }) }]
  const byHand = (primary = false): Action => ({ label: 'Set up by hand', primary, local: true, onClick: steps })
  const done: Action = { label: 'Hand-setup steps', local: true, onClick: steps }
  const adoption = item.status.adoption
  switch (stageOf(item)) {
    case 'black_hole':
      return { actions: [{ label: 'Take it out of the Black hole', onClick: () => change(item, { black_hole: false }) }] }
    case 'untrusted':
      return { bar: <Trust item={item} blocker={blocker} />, actions: [{ ...holed, half: false }] }
    case 'offered':
    case 'waiting':
      return { bar: <Adopt item={item} />, actions: [byHand(), ...keepOut] }
    case 'adopting':
      return { bar: <Adopting item={item} />, actions: [] }
    case 'failed':
      return adoption?.retry ? { bar: <Adopt item={item} />, actions: [byHand(), ...keepOut] } : { actions: [byHand(true), ...keepOut] }
    case 'adopted':
      if (adoption?.upgrade?.upgrading) return { bar: <Upgrade item={item} />, actions: [] }
      return {
        bar: (adoptedCheckFailed(item) || installable(item)) && (
          <div className="space-y-3">
            {adoptedCheckFailed(item) && <CheckSettings item={item} />}
            <Upgrade item={item} />
          </div>
        ),
        actions: [{ label: 'Un-adopt', local: true, onClick: unadopt }],
      }
    case 'unadopted':
      return { actions: [{ label: 'Adopt again', onClick: () => change(item, { adopted: true }) }, done, ...keepOut] }
    case 'by_hand': {
      if (item.status.check === 'passed') return { actions: [done, ...keepOut] }
      const kind = item.spec.kind === 'access_point' ? 'access point' : 'switch'
      return { bar: adoption && <p className="text-center text-sm text-slate-600">Factory reset the {kind} to adopt it.</p>, actions: [byHand(true), ...keepOut] }
    }
  }
}

/** What needs the owner, in cards: another DHCP server, and what the router tried and failed at, in its words. */
function Attention({ item }: { item: Infrastructure }) {
  const { adoption, dhcp_server, adoptable } = item.status
  const stage = stageOf(item)
  const ports = stage === 'adopted' && adoption?.ports ? portsLine(adoption.ports) : null
  const radio = stage === 'adopted' && item.status.online && adoption?.radio ? radioLine(adoption.radio) : null
  return (
    <>
      {dhcp_server && <p className="mt-4 rounded-2xl bg-amber-50 p-4 text-amber-900">{adoptable ? 'Turn off its DHCP server, or adopt it.' : 'Turn off its DHCP server.'}</p>}
      {stage === 'failed' && adoption && (
        <div className={`${FAILED} space-y-2`}>
          <p>{adoption.why}</p>
          {adoption.last_seen && <p>{adoption.last_seen}</p>}
          {adoption.recovery_password_available && <p>Sign in to it with the admin password below, or with its factory one.</p>}
        </div>
      )}
      {ports?.tone === 'failed' && <p className={FAILED}>{ports.text}</p>}
      {radio?.tone === 'failed' && <p className={FAILED}>{radio.text}</p>}
      {stage === 'adopted' && adoption?.upgrade?.failure && <p className={FAILED}>{adoption.upgrade.failure}</p>}
    </>
  )
}

const FAILED = 'mt-4 rounded-2xl border border-orange-300 bg-orange-50 p-4 text-orange-950'

/** The router, or an inferred switch: its name, its ports or links, and what it is. */
function WorkedOutSheet({ item, open, onClose, onSettings, port, follow }: SheetProps & { item: Infrastructure; onSettings?: () => void; port?: number; follow?: Follow }) {
  const settings = () => {
    onClose()
    if (onSettings) setTimeout(onSettings, SLIDE_AWAY)
  }
  const openSheet = useOpenSheet()
  const wan = useLive('wans')?.[0]
  const internet = wan && internetState(wan)
  const inferred = item.spec.kind === 'inferred_switch'
  const unusable = useSystem()?.wifi_unusable && item.spec.kind === 'appliance'
  const rows: [string, ReactNode][] = []
  if (inferred) rows.push(['Setup', 'Not managed'], ['Model', 'An unmanaged switch, or virtual machines'])
  else if (item.status.ip_address) rows.push(['Address', <Address address={item.status.ip_address} />])
  return (
    <BottomSheet open={open} onClose={onClose} label={item.spec.name}>
      <div className="flex items-center gap-3">
        <Disc item={item} />
        <h2 className="min-w-0 flex-1 truncate text-xl font-bold">{item.spec.name}</h2>
      </div>
      {hasPanel(item) && <PortPanel item={item} initial={port} follow={follow} />}
      <ItemAnomalies item={item} />
      {onSettings && internet && (
        <button type="button" onClick={() => openSheet((sheet) => <InternetSheet daily {...sheet} />)} className="mt-6 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 text-left shadow-sm active:bg-slate-50">
          <span className="min-w-0 flex-1 py-2">
            <span className="block font-medium">Internet</span>
            <span className={cx('block truncate text-sm', internet.color)}>{internet.text}</span>
          </span>
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      )}
      {!hasPanel(item) && <ItemLinks item={item} follow={follow} />}
      {rows.length > 0 && <DetailList rows={rows} />}
      {unusable && <p className="mt-4 px-1 text-sm text-slate-600">{UNUSABLE}</p>}
      {item.spec.kind === 'appliance' && <SpeedSection id={INTERNET} title="Internet speed" />}
      {onSettings && (
        <button type="button" onClick={settings} className="mt-6 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 text-left shadow-sm active:bg-slate-50">
          <span className="min-w-0 flex-1 font-medium">Settings</span>
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      )}
    </BottomSheet>
  )
}

/** What each item is, as its disc says it. */
const KIND = { appliance: 'Router', switch: 'Switch', access_point: 'Access point', inferred_switch: 'Inferred switch' } satisfies Record<Infrastructure['spec']['kind'], string>

/** The map's disc for it, beside its name (#176), greyed while nobody trusted it, as on the map. */
function Disc({ item }: { item: Infrastructure }) {
  const anomalies = useLive('anomalies') ?? []
  const untrusted = item.spec.trusted === false
  return <HubDisc node={itemNode(item, anomalies)} label={untrusted ? `${KIND[item.spec.kind]}, not trusted yet` : KIND[item.spec.kind]} greyed={untrusted} />
}
