// First boot, before Activate: the wizard, on the device that drives setup (docs/design/first-boot.md:
// one device drives setup at a time). It follows `setup` live, so a takeover from another device
// shows here at once:
//
// - opening setup while nobody drives it takes it, once per page load: from then on this device
//   drives it (from a browser the appliance can't tell apart from no device, that changes nothing);
// - while another device drives it, or after another took it from this page, the page offers to
//   take over instead of the wizard (`TakeOverPage`);
// - once it is activated, nobody drives it: the app shows the daily view, not the takeover page.
//
// Once the admin password exists, a takeover signs the other device out, so its page hears no more
// over the live socket: the appliance tells it its session ended, and the app shows the takeover
// page there, which takes the password (App.tsx).
import { useEffect, useRef, useState } from 'react'
import { api, type Setup } from '../api/client'
import { useLive } from '../api/live'
import { SILENT, write } from '../api/write'
import { TakeOverPage } from './takeover/TakeOverPage'
import { Wizard } from './Wizard'

export function FirstBoot({ setup, onChange, drove, onDriving, refresh }: {
  setup: Setup
  onChange: (setup: Setup) => void
  /** This page has driven setup since it loaded. */
  drove: boolean
  /** Called when the appliance says this page drives setup. */
  onDriving: () => void
  /** Asks the appliance where setup is again, as when a takeover was refused. */
  refresh: () => void
}) {
  // The newer of what the app last asked and what the live topic last said.
  const live = useLive('setup')?.[0]
  const [latest, setLatest] = useState(setup)
  useEffect(() => setLatest(setup), [setup])
  useEffect(() => void (live && setLatest(live)), [live])
  const { driven_by: drivenBy, driven_by_this_device: here } = latest.status

  useEffect(() => void (here && onDriving()), [here, onDriving])

  // Activated, as the live topic may say before Activate's own answer comes, or instead of it once the
  // setup Wi-Fi it was sent over is gone (#300): the daily view, with nobody driving setup any more.
  const activated = latest.status.activated
  useEffect(() => void (activated && onChange(latest)), [activated, latest, onChange])

  // Setup as the app has it now, for the claim's answer, which may come after a move's.
  const now = useRef(setup)
  useEffect(() => void (now.current = setup), [setup])

  const claimed = useRef(false)
  useEffect(() => {
    if (claimed.current || drivenBy !== null) return
    claimed.current = true
    // Nobody tapped anything: a claim that fails says nothing, and the page offers to take over.
    const asked = now.current
    void write(api.POST('/api/v1/setup/takeover'), SILENT).then(({ data }) => {
      if (!data) return
      // Someone quick is a step further by now: only who drives setup is news then, not the step.
      const { driven_by, driven_by_this_device } = data.status
      onChange(now.current === asked ? data : { ...now.current, status: { ...now.current.status, driven_by, driven_by_this_device } })
    })
  }, [drivenBy, onChange])

  if (activated) return null
  if (!here && (drivenBy !== null || drove)) {
    return <TakeOverPage moved={drove} signIn={false} setup={latest} onTookOver={onChange} onRefused={refresh} />
  }
  return <Wizard setup={setup} onChange={onChange} />
}
