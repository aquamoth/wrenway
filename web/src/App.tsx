// The app shell, phone first. It asks the appliance where setup is (`GET /api/v1/setup`) first:
//
// - refused with 401: the admin password exists and this browser has no session, so it shows the
//   sign-in page, and once signed in asks again;
// - before Activate, the first-boot wizard (setup/) at the step the appliance kept;
// - once the appliance is activated, the daily view (daily/), for good.
import { useCallback, useEffect, useState } from 'react'
import { api, type Setup } from './api/client'
import { Daily } from './daily/Daily'
import { Wizard } from './setup/Wizard'
import { SignInPage } from './signin/SignInPage'

/** What the appliance said about this browser: nothing yet, sign in first, or where setup is. */
type Gate = { kind: 'asking' } | { kind: 'sign-in' } | { kind: 'in'; setup: Setup }

export function App() {
  const [gate, setGate] = useState<Gate>({ kind: 'asking' })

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

  // Nothing until the appliance has answered, so the page never shows the wrong thing first.
  if (gate.kind === 'asking') return null
  if (gate.kind === 'sign-in') return <SignInPage onSignedIn={ask} />
  if (gate.setup.status.activated) return <Daily />
  return <Wizard setup={gate.setup} onChange={(setup) => setGate({ kind: 'in', setup })} />
}
