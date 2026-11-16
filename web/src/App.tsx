// The app shell: the daily view's pages, phone first (variant A of prototype/daily-phone-ui).
// Each page is a folder under pages/. A page added to PAGES gets a tab; the tab bar appears once
// there are two pages, since a bar with one tab has nothing to choose.
import { useState, type ComponentType } from 'react'
import { DevicesPage } from './pages/devices/DevicesPage'
import { cx } from './ui/cx'

type Page = { id: string; label: string; icon: string; Page: ComponentType }

const PAGES: Page[] = [{ id: 'devices', label: 'Devices', icon: '📱', Page: DevicesPage }]

export function App() {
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
