// The daily view: what an activated appliance opens on, grown from variant A of
// prototype/daily-phone-ui. Four tabs, Home, Family, Network and Devices, in a tab bar at the bottom
// of a phone's screen, and the bottom sheets any tab opens (sheets.tsx).
//
// While a confirm window is open, or the page has lost the appliance, the banner lies over the top of
// every tab and sheet (confirm/).
//
// Each tab's page is a folder under pages/ and an entry in TABS. The tab shown is kept in the
// address (`#family`), so a reload stays on it.
import { useState, type ComponentType } from 'react'
import { HomeTab } from '../pages/home/HomeTab'
import { FamilyTab } from '../pages/family/FamilyTab'
import { NetworkTab } from '../pages/network/NetworkTab'
import { DevicesTab } from '../pages/devices/DevicesTab'
import { ConfirmBanner } from '../confirm/ConfirmBanner'
import { ConfirmWhenReached } from '../confirm/confirm'
import { cx } from '../ui/cx'
import { SheetHost } from './sheets'
import type { TabId, TabProps } from './tab'

const TABS: { id: TabId; label: string; icon: string; Page: ComponentType<TabProps> }[] = [
  { id: 'home', label: 'Home', icon: '🏠', Page: HomeTab },
  { id: 'family', label: 'Family', icon: '👪', Page: FamilyTab },
  { id: 'network', label: 'Network', icon: '📶', Page: NetworkTab },
  { id: 'devices', label: 'Devices', icon: '📱', Page: DevicesTab },
]

/** The tab the address names, or the first. */
const tabInAddress = () => TABS.find((t) => `#${t.id}` === location.hash) ?? TABS[0]

export function Daily() {
  const [current, setCurrent] = useState(tabInAddress)
  const go = (id: TabId) => {
    const tab = TABS.find((t) => t.id === id) ?? TABS[0]
    history.replaceState(null, '', `#${tab.id}`)
    setCurrent(tab)
    window.scrollTo(0, 0)
  }
  const { Page } = current
  return (
    <SheetHost>
      <ConfirmBanner />
      <ConfirmWhenReached />
      <div className="min-h-dvh">
        <main className="pt-safe mx-auto w-full max-w-3xl px-4 pb-28">
          <Page go={go} />
        </main>
        <nav aria-label="Tabs" className="pb-safe fixed inset-x-0 bottom-0 z-30 grid grid-cols-4 border-t border-slate-200 bg-white/95 backdrop-blur">
          {TABS.map((t) => (
            <button
              key={t.id}
              type="button"
              aria-current={t.id === current.id ? 'page' : undefined}
              onClick={() => go(t.id)}
              className={cx('flex flex-col items-center py-2 text-[11px] font-medium', t.id === current.id ? 'text-blue-600' : 'text-slate-500')}
            >
              <span className="text-xl" aria-hidden="true">{t.icon}</span>
              {t.label}
            </button>
          ))}
        </nav>
      </div>
    </SheetHost>
  )
}
