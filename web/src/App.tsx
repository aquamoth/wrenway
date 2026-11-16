// The app shell, phone first. It asks the appliance where setup is (`GET /api/v1/setup`) first:
//
// - refused with 401: the admin password exists and this browser has no session, so it shows the
//   sign-in page, and once signed in asks again;
// - before Activate, the first-boot wizard (setup/) at the step the appliance kept;
// - once the appliance is activated, the daily view, for good. Until it has its four tabs, that is
//   the Devices page.
//
// Each page of the daily view is a folder under pages/. A page added to PAGES gets a tab; the tab
// bar appears once there are two pages, since a bar with one tab has nothing to choose.
import { useCallback, useEffect, useState, type ComponentType } from 'react'
import { api, type Setup } from './api/client'
import { DevicesPage } from './pages/devices/DevicesPage'
import { Wizard } from './setup/Wizard'
import { SignInPage } from './signin/SignInPage'
import { cx } from './ui/cx'

type Page = { id: string; label: string; icon: string; Page: ComponentType }

const PAGES: Page[] = [{ id: 'devices', label: 'Devices', icon: '📱', Page: DevicesPage }]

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

function Daily() {
  const [current, setCurrent] = useState(PAGES[0].id)
  const { Page } = PAGES.find((p) => p.id === current) ?? PAGES[0]
  return (
    <div className="min-h-dvh">
      <main className={cx('pt-safe mx-auto w-full max-w-3xl px-4', PAGES.length > 1 ? 'pb-28' : 'pb-10')}>
        <Page />
      </main>
      {PAGES.length > 1 && (
        <nav className="pb-safe fixed inset-x-0 bottom-0 z-30 grid border-t border-slate-200 bg-white/95 backdrop-blur" style={{ gridTemplateColumns: `repeat(${PAGES.length}, 1fr)` }}>
          {PAGES.map((p) => (
            <button key={p.id} onClick={() => setCurrent(p.id)} className={cx('flex flex-col items-center py-2 text-[11px] font-medium', p.id === current ? 'text-blue-600' : 'text-slate-500')}>
              <span className="text-xl">{p.icon}</span>
              {p.label}
            </button>
          ))}
        </nav>
      )}
    </div>
  )
}
