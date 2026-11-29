// The app shell, phone first. It asks the appliance where setup is (`GET /api/v1/setup`) first:
//
// - refused with 401: the admin password exists and this browser has no session, so it shows the
//   sign-in page, and once signed in asks again; a page that drove setup until another device took
//   it over (and so was signed out) shows the takeover page instead, which takes the password;
// - before Activate, first boot (setup/FirstBoot.tsx): the wizard at the step the appliance kept, on
//   the device that drives setup;
// - once the appliance is activated, the daily view (daily/), for good.
//
// When the appliance shuts this browser out of the live socket, as when a takeover ended its
// session, it asks again, so the page follows within seconds.
import { useCallback, useEffect, useState } from 'react'
import { api, type Setup } from './api/client'
import { onShutOut } from './api/live'
import { Daily } from './daily/Daily'
import { FirstBoot } from './setup/FirstBoot'
import { TakeOverPage } from './setup/takeover/TakeOverPage'
import { SignInPage } from './signin/SignInPage'

/** What the appliance said about this browser: nothing yet, sign in first, or where setup is. */
type Gate = { kind: 'asking' } | { kind: 'sign-in' } | { kind: 'in'; setup: Setup }

export function App() {
  const [gate, setGate] = useState<Gate>({ kind: 'asking' })
  // Whether this page has driven setup since it loaded: once another device takes it over, the page
  // says setup moved, rather than only asking to sign in.
  const [drove, setDrove] = useState(false)
  const driving = useCallback(() => setDrove(true), [])
  const show = useCallback((setup: Setup) => setGate({ kind: 'in', setup }), [])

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

  // Shut out of the live socket: if this browser is signed out now, show that. A browser that is
  // still signed in (its socket opened before it had a session) carries on where it is.
  useEffect(
    () =>
      onShutOut(async () => {
        const { response } = await api.GET('/api/v1/setup')
        if (response.status === 401) setGate({ kind: 'sign-in' })
      }),
    [],
  )

  // Nothing until the appliance has answered, so the page never shows the wrong thing first.
  if (gate.kind === 'asking') return null
  if (gate.kind === 'sign-in') return drove ? <TakeOverPage moved signIn onTookOver={show} /> : <SignInPage onSignedIn={ask} />
  if (gate.setup.status.activated) return <Daily />
  return <FirstBoot setup={gate.setup} onChange={show} drove={drove} onDriving={driving} />
}
