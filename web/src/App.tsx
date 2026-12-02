// The app shell, phone first. It asks the appliance where setup is (`GET /api/v1/setup`) first:
//
// - refused with 401: the admin password exists and this browser has no session, so it shows the
//   sign-in page, and once signed in asks again; a page that drove setup until another device took
//   it over (and so was signed out) shows the takeover page instead, which takes the password;
// - before Activate, first boot (setup/FirstBoot.tsx): the wizard at the step the appliance kept, on
//   the device that drives setup;
// - once the appliance is activated, the daily view (daily/), for good.
//
// When the appliance says over the live socket that this browser's session ended, as at a takeover
// of setup, it shows that at once. Once the appliance accepted a factory reset from this page, the page
// shows only that the router is erasing everything and shutting down (system/ShutDownPage.tsx).
// Once it accepted an install from this page, the page follows only the install, under the banner,
// until it is over (system/InstallPage.tsx), even signed out meanwhile: it then loads afresh, onto the
// router back from its disk.
//
// On first boot and in the daily view the page follows the appliance live, and the banner at the top
// (confirm/ConfirmBanner.tsx) says when it has lost it, as when a cable is pulled. A change the router
// reverted because nobody confirmed it in time shows on them too, red, until someone taps OK
// (confirm/RevertNotice.tsx); a window whose deadline passed while the page couldn't reach the router
// says, orange, that the router reverts it (confirm/OverdueNotice.tsx). The sign-in page follows
// nothing, and has no banner.
import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { api, type Setup } from './api/client'
import { onSignedOut } from './api/live'
import { Unreachable, useLost } from './api/reach'
import { ConfirmBanner } from './confirm/ConfirmBanner'
import { OverdueNotice } from './confirm/OverdueNotice'
import { RevertNotice } from './confirm/RevertNotice'
import { Daily } from './daily/Daily'
import { FirstBoot } from './setup/FirstBoot'
import { TakeOverPage } from './setup/takeover/TakeOverPage'
import { SignInPage } from './signin/SignInPage'
import { ShutDownPage } from './system/ShutDownPage'
import { useShutDown } from './system/shutDown'
import { InstallPage } from './system/InstallPage'
import { useInstalling } from './system/install'
import { RefusalNote } from './ui/Refusal'

/** What the appliance said about this browser: nothing yet, sign in first, or where setup is. */
type Gate = { kind: 'asking' } | { kind: 'sign-in' } | { kind: 'in'; setup: Setup }

export function App() {
  // Once the appliance accepted this page's factory reset, there is nothing else to show.
  const down = useShutDown()
  return (
    <>
      {down ? <ShutDownPage /> : <Gated />}
      <RefusalNote />
    </>
  )
}

/** The page the appliance's answer about this browser calls for. */
function Gated() {
  const [gate, setGate] = useState<Gate>({ kind: 'asking' })
  // Whether this page has driven setup since it loaded: once another device takes it over, the page
  // says setup moved, rather than only asking to sign in.
  const [drove, setDrove] = useState(false)
  const driving = useCallback(() => setDrove(true), [])
  const show = useCallback((setup: Setup) => setGate({ kind: 'in', setup }), [])
  const installing = useInstalling()

  const ask = useCallback(async () => {
    try {
      const { data, response } = await api.GET('/api/v1/setup')
      if (data) setGate({ kind: 'in', setup: data })
      else if (response.status === 401) setGate({ kind: 'sign-in' })
      else throw new Error(`setup answered ${response.status}`)
    } catch {
      // The core isn't answering, say while it restarts: ask again soon.
      setTimeout(ask, 1000)
    }
  }, [])
  useEffect(() => void ask(), [ask])

  useEffect(() => onSignedOut(() => setGate({ kind: 'sign-in' })), [])

  // Nothing until the appliance has answered, so the page never shows the wrong thing first.
  if (gate.kind === 'asking') return null
  // An install this page started goes on to its end whatever else is said meanwhile: the router back
  // from its disk with a configuration file brought never had this page's session.
  if (installing) {
    return (
      <Followed>
        <InstallPage installing={installing} />
      </Followed>
    )
  }
  if (gate.kind === 'sign-in') return drove ? <TakeOverPage moved signIn onTookOver={show} onRefused={ask} /> : <SignInPage onSignedIn={ask} />
  // The banner follows the appliance live, as both do: it says when this page has lost it.
  return (
    <Followed>
      {gate.setup.status.activated ? <Daily /> : <FirstBoot setup={gate.setup} onChange={show} drove={drove} onDriving={driving} refresh={ask} />}
    </Followed>
  )
}

/**
 * A page that follows the appliance live, with the banner over it. While the banner says the page
 * can't reach the router, every control in it that sends a request is grayed out (api/reach.ts).
 */
function Followed({ children }: { children: ReactNode }) {
  const reach = useLost()
  return (
    <Unreachable.Provider value={reach.lost}>
      <ConfirmBanner reach={reach} />
      <RevertNotice />
      <OverdueNotice />
      {children}
    </Unreachable.Provider>
  )
}
