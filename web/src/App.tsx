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
// router back from its disk. While the router writes an upgrade, whichever page started it, every
// signed-in page follows only the upgrade, with Cancel, until the router is back from its restart
// (system/UpgradePage.tsx).
//
// On first boot and in the daily view the page follows the appliance live, and the banner at the top
// (confirm/ConfirmBanner.tsx) says when it has lost it, as when a cable is pulled. A change the router
// reverted because nobody confirmed it in time shows on them too, red, until someone taps OK
// (confirm/RevertNotice.tsx); a window whose deadline passed while the page couldn't reach the router
// says, orange, that the router reverts it (confirm/OverdueNotice.tsx). The sign-in page follows
// nothing, and has no banner.
//
// A page opened at the router's address follows its device to the router's address in its new
// subnet, signed in (#195, api/handoff.ts): while the device moves it holds a one-time sign-in to
// hand over, and once it has lost the router it opens the new address with it. A page that arrives
// with one, and has no session there, signs in with it; refused, the sign-in page says the router's
// address changed.
//
// A page that came to the router at its old address, once the DHCP server there is
// silenced, says so at the top of every page, sign-in included, counting down to when that address
// stops working (system/OldAddressBanner.tsx, #320).
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { api, type Setup } from './api/client'
import { arrivedWith, followTo, followUrl, handOff, HANDOFF_REFRESH, signInHanded } from './api/handoff'
import { onSignedOut, useLive } from './api/live'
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
import { OldAddressBanner } from './system/OldAddressBanner'
import { InstallPage } from './system/InstallPage'
import { useInstalling } from './system/install'
import { UpgradePage, useUpgrade } from './system/UpgradePage'
import { RefusalNote } from './ui/Refusal'

/** What the appliance said about this browser: nothing yet, sign in first, or where setup is. */
type Gate = { kind: 'asking' } | { kind: 'sign-in'; moved?: boolean } | { kind: 'in'; setup: Setup }

export function App() {
  // Once the appliance accepted this page's factory reset, there is nothing else to show.
  const down = useShutDown()
  return (
    <>
      {!down && <OldAddressBanner />}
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
  const handed = useRef(false)

  const ask = useCallback(async () => {
    try {
      const { data, response } = await api.GET('/api/v1/setup')
      if (data) setGate({ kind: 'in', setup: data })
      else if (response.status === 401) {
        // Arrived from the router's old address with a sign-in handed over: once.
        const token = arrivedWith()
        if (token && !handed.current) {
          handed.current = true
          if ((await signInHanded(token)).response.ok) return void ask()
          return setGate({ kind: 'sign-in', moved: true })
        }
        setGate({ kind: 'sign-in' })
      }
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
  if (gate.kind === 'sign-in') return drove ? <TakeOverPage moved signIn onTookOver={show} onRefused={ask} /> : <SignInPage onSignedIn={ask} moved={gate.moved} />
  // The banner follows the appliance live, as both do: it says when this page has lost it.
  return (
    <Followed>
      {gate.setup.status.activated ? <Activated /> : <FirstBoot setup={gate.setup} onChange={show} drove={drove} onDriving={driving} refresh={ask} />}
    </Followed>
  )
}

/** The daily view, or, while the router upgrades itself, only that (system/UpgradePage.tsx). */
function Activated() {
  const upgrade = useUpgrade()
  return upgrade ? <UpgradePage upgrade={upgrade} /> : <Daily />
}

/**
 * A page that follows the appliance live, with the banner over it. While the banner says the page
 * can't reach the router, every control in it that sends a request is grayed out (api/reach.ts).
 */
function Followed({ children }: { children: ReactNode }) {
  const reach = useLost()
  useFollowDevice(reach.lost)
  return (
    <Unreachable.Provider value={reach.lost}>
      <ConfirmBanner reach={reach} />
      <RevertNotice />
      <OverdueNotice />
      {children}
    </Unreachable.Provider>
  )
}

/**
 * Follows this page's device to the router's address in its new subnet, when the page was opened at
 * another of its addresses (api/handoff.ts): while the device moves, it holds a fresh one-time
 * sign-in to hand over, and once the page has lost the router (`lost`), it opens the new address with
 * it.
 */
function useFollowDevice(lost: boolean) {
  const to = followTo(window.location.hostname, useLive('devices'))
  const held = useRef<{ to: string; token: string }>(undefined)
  useEffect(() => {
    if (!to) return
    let stopped = false
    const ask = async () => {
      const { data } = await handOff()
      if (data && !stopped) held.current = { to, token: data.token }
    }
    void ask()
    const every = setInterval(ask, HANDOFF_REFRESH)
    return () => {
      stopped = true
      clearInterval(every)
    }
  }, [to])
  useEffect(() => {
    const follow = held.current
    if (lost && follow) window.location.assign(followUrl(follow.to, window.location.port, follow.token))
  }, [lost])
}
