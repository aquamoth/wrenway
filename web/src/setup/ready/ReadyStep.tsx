// The last step: what was set, then Activate, the one-time button that ends first boot. Grown from
// the Ready page on prototype/first-boot-journey. Each line shows only what this build sets.
//
// On a box with one port (#278), whose LAN side is its own radio, everyone is on the setup Wi-Fi:
// the page says only what to do once Activate has put the household's Wi-Fi in its place, in one
// line. The page confirms by itself once it reaches the router again (confirm/confirm.ts).
//
// Under what was set is Automatic updates (#399), on unless the owner turns it off here,
// and Time zone while the router knows none (#475).
//
// Activate needs only the admin password and the internet port: internet itself is not required, since
// a router may run in a lab without it, or its modem come up later. While the router has found no
// internet port, the page has the owner choose one, so that port is never part of the home network
// from Activate on (#488); without one, Activate asks first whether to go without internet (#507). And while another router hands out addresses on the LAN, the
// appliance refuses it (#318): the button is disabled, and an orange warning card at the top of the
// page names that router, in one line, by the name the map gives it, or by its port while the
// appliance knows it by nothing else. So it does while a DHCP server answers on one of the router's
// own VLANs behind a port (#319), which comes first: the card says to unplug that port, or turn that
// DHCP off. It is the one primary button filled green. Once the
// appliance says it is activated, the wizard asks where setup is again, and the app leaves it for
// the daily view.
import { useRef, useState } from 'react'
import { api, isUnreachable, type Wan } from '../../api/client'
import { useLive } from '../../api/live'
import { IN_PLACE, write } from '../../api/write'
import { ROUTER } from '../../pages/network/tree'
import { AutomaticUpdates } from '../../system/AutomaticUpdates'
import { useFirmware } from '../../system/firmware'
import { useTimeZone } from '../../system/timeZone'
import { TimeZoneField } from '../../system/TimeZoneField'
import { offline, online as isOnline } from '../../wan/internet'
import { ConfirmDialog } from '../../ui/ConfirmDialog'
import { CHOOSE_PORT, NOTHING_REACHES_IT, portUnknown, WanPorts } from '../../wan/WanPorts'
import { useOnePort } from '../onePort'
import { StepActions, type StepProps } from '../step'

export function ReadyStep({ setup, refresh }: StepProps) {
  const wan = useLive('wans')?.[0]
  const online = !!wan && isOnline(wan)
  // The Wi-Fi, once there is one to configure: the wizard then has its step too.
  const wifi = useLive('wifi')?.[0]
  const onePort = useOnePort()
  const { firmware, spec, save } = useFirmware()
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const [asking, setAsking] = useState(false)
  const canActivate = setup.status.password_saved
  const heldBack = useHeldBack()
  // On a box with one port, that port is the internet's.
  const needsPort = !!wan && !onePort && portUnknown(wan)

  const activate = async (without = false) => {
    if (busy) return
    setAsking(false)
    setBusy(true)
    setFailed(false)
    try {
      if (wan && without) {
        const { refusal } = await write(api.PATCH('/api/v1/wans/{id}', { params: { path: { id: wan.id } }, body: { spec: { port: null, mobile: false } } }), IN_PLACE)
        if (refusal) return setFailed(!isUnreachable(refusal))
      }
      const { refusal, response } = await write(api.POST('/api/v1/setup/activate'), IN_PLACE)
      // 409: another browser activated it meanwhile, which is just as done.
      if (!refusal || response.status === 409) return await refresh()
      // A request that didn't get through says so over the screen; the button needn't add "try again".
      if (!isUnreachable(refusal)) setFailed(true)
    } finally {
      setBusy(false)
    }
  }

  const label = !canActivate ? 'Activate · needs a password' : failed ? 'Activate · try again' : 'Activate'
  return (
    <>
      {heldBack && <HeldBack>{heldBack}</HeldBack>}
      {wan && <InternetPort wan={wan} asks={needsPort} />}
      <ul className="divide-y divide-slate-200">
        <Line done={online}>{online ? 'Internet' : wan && offline(wan) ? 'No internet' : 'No internet yet'}</Line>
        <Line done={canActivate}>Admin password</Line>
        {wifi && <Line done>{`Wi-Fi ${wifi.spec.name}`}</Line>}
      </ul>
      {firmware?.upgradeable && spec && (
        <div className="flex min-h-14 items-center gap-3 border-t border-slate-200">
          <AutomaticUpdates spec={spec} save={save} />
        </div>
      )}
      <UnknownTimeZone />
      {wifi && onePort && <p className="my-3 text-sm text-slate-600">After Activate, join the Wi-Fi {wifi.spec.name}, then come back to this page.</p>}
      {wifi && !onePort && <p className="my-3 text-sm text-slate-600">After activation, you can change your Wi-Fi in <strong>Home → Wi-Fi</strong>.</p>}
      {wifi?.status.access_points.includes(ROUTER) && !onePort && <p className="my-3 text-sm text-slate-600">If you joined the router’s setup Wi-Fi, switch to {wifi.spec.name} after Activate and reopen Wrenway. Unless a signed-in device reaches Wrenway within 6½ minutes, setup Wi-Fi returns. A wired device can stay connected.</p>}
      <StepActions actions={[{ label, primary: true, leaves: true, tone: 'go', disabled: !canActivate || !!heldBack, pending: busy, onClick: () => (needsPort ? setAsking(true) : activate()) }]} />
      <ConfirmDialog open={asking} title="Activate without internet?" action="Activate" onConfirm={() => activate(true)} onCancel={() => setAsking(false)}>
        {NOTHING_REACHES_IT}
      </ConfirmDialog>
    </>
  )
}

/** The internet port, when the router had found none as this was first shown: it stays once one is chosen, to choose again. */
function InternetPort({ wan, asks }: { wan: Wan; asks: boolean }) {
  const asked = useRef(false)
  asked.current ||= asks
  if (!asked.current) return null
  return (
    <section aria-labelledby="internet-port" className="mb-4">
      <h2 id="internet-port" className="mb-2 font-semibold">{CHOOSE_PORT}</h2>
      <WanPorts wan={wan} labelledBy="internet-port" />
    </section>
  )
}

/** The time zone, when the router knew none as this was first shown: it stays once one is chosen. */
function UnknownTimeZone() {
  const { timeZone, save } = useTimeZone()
  const asks = useRef<boolean>(undefined)
  if (!timeZone) return null
  asks.current ??= !timeZone.spec.name
  if (!asks.current) return null
  return (
    <div className="flex min-h-14 items-center border-t border-slate-200">
      <TimeZoneField timeZone={timeZone} save={save} />
    </div>
  )
}

/** What to do before Activate, while another DHCP server holds it back: one on a VLAN of the router's (#319), or on the LAN (#318); `undefined` while none does. */
function useHeldBack(): string | undefined {
  const infrastructure = useLive('infrastructure')
  const devices = useLive('devices')
  const wan = useLive('wans')?.[0]?.status
  const onVlan = wan?.vlan_servers[0]
  if (onVlan) return `Unplug port ${onVlan.port}, or turn off DHCP on VLAN ${onVlan.vlan} behind it.`
  const port = wan?.other_routers[0]
  const named = infrastructure?.find((i) => i.status.dhcp_server)?.spec.name ?? devices?.find((d) => d.status.dhcp_server)?.spec.name
  const server = named ?? (port === undefined ? undefined : `the router on port ${port}`)
  return server && `Turn off DHCP on ${server}, or adopt it.`
}

/** What to do before Activate, as a warning card outlined orange, as a device sheet's are. */
function HeldBack({ children }: { children: string }) {
  return (
    <div role="alert" className="mb-4 flex gap-3 rounded-2xl border border-orange-300 bg-orange-50 p-4 font-medium text-orange-950">
      <span aria-hidden="true">⚠</span>
      <p>{children}</p>
    </div>
  )
}

function Line({ done, children }: { done: boolean; children: string }) {
  return (
    <li className="flex gap-3 py-2">
      <span className={done ? 'text-emerald-600' : 'text-slate-300'} aria-hidden="true">{done ? '✓' : '–'}</span>
      <span className={done ? '' : 'text-slate-500'}>{children}</span>
    </li>
  )
}
