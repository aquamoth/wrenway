// The app shell, phone first. Before Activate the appliance is in first boot and shows the setup
// wizard (setup/); after it, the daily view (variant A of prototype/daily-phone-ui).
//
// Nothing activates the appliance yet (the Activate slice), so until the `setup` resource says
// which to show, the address decides: the wizard at /, and the daily view at /#devices. A hash,
// not a path, so that any server of the built web UI serves it unchanged.
//
// Each page of the daily view is a folder under pages/. A page added to PAGES gets a tab; the tab
// bar appears once there are two pages, since a bar with one tab has nothing to choose.
import { useState, useSyncExternalStore, type ComponentType } from 'react'
import { DevicesPage } from './pages/devices/DevicesPage'
import { Wizard } from './setup/Wizard'
import { cx } from './ui/cx'

type Page = { id: string; label: string; icon: string; Page: ComponentType }

const PAGES: Page[] = [{ id: 'devices', label: 'Devices', icon: '📱', Page: DevicesPage }]

export function App() {
  const hash = useSyncExternalStore(onHashChange, () => location.hash)
  return hash === '#devices' ? <Daily /> : <Wizard />
}

function onHashChange(listener: () => void) {
  window.addEventListener('hashchange', listener)
  return () => window.removeEventListener('hashchange', listener)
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
