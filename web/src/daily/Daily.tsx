// The daily view: what an activated appliance opens on, grown from variant A of
// prototype/daily-phone-ui. Five tabs, Home, Family, Network, Devices and Settings, in a tab bar at
// the bottom of a phone's screen, and the bottom sheets any tab opens (sheets.tsx). A tab with
// buttons of its own (Settings) puts them in an action bar pinned above the tab bar (tab.tsx).
//
// While a confirm window is open, or the page has lost the appliance, the banner lies over the top of
// every tab and sheet (confirm/; the app shows it, App.tsx).
//
// Each tab's page is a folder under pages/ and an entry in TABS. The tab shown is kept in the
// address (`#family`), so a reload stays on it.
import { useState, type ComponentType } from 'react'
import { HomeTab } from '../pages/home/HomeTab'
import { FamilyTab } from '../pages/family/FamilyTab'
import { NetworkTab } from '../pages/network/NetworkTab'
import { DevicesTab } from '../pages/devices/DevicesTab'
import { SettingsTab } from '../pages/settings/SettingsTab'
import { ConfirmWhenReached } from '../confirm/confirm'
import { cx } from '../ui/cx'
import { SheetHost } from './sheets'
import { TabActionSlot, type TabId, type TabProps } from './tab'

const TABS: { id: TabId; label: string; icon: string; Page: ComponentType<TabProps> }[] = [
  { id: 'home', label: 'Home', icon: '🏠', Page: HomeTab },
  { id: 'family', label: 'Family', icon: '👪', Page: FamilyTab },
  { id: 'network', label: 'Network', icon: '📶', Page: NetworkTab },
  { id: 'devices', label: 'Devices', icon: '📱', Page: DevicesTab },
  { id: 'settings', label: 'Settings', icon: '⚙️', Page: SettingsTab },
]

/** The tab the address names, or the first. */
const tabInAddress = () => TABS.find((t) => `#${t.id}` === location.hash) ?? TABS[0]

export function Daily() {
  const [current, setCurrent] = useState(tabInAddress)
  const [bar, setBar] = useState<HTMLElement | null>(null)
  const go = (id: TabId) => {
    const tab = TABS.find((t) => t.id === id) ?? TABS[0]
    history.replaceState(null, '', `#${tab.id}`)
    setCurrent(tab)
    window.scrollTo(0, 0)
  }
  const { Page } = current
  return (
    <SheetHost>
      <ConfirmWhenReached />
      {/* The bars stick to the bottom of the screen, but keep their room: nothing ends up under them. */}
      <div className="flex min-h-dvh flex-col">
        <main className="pt-safe mx-auto w-full max-w-3xl flex-1 px-4 pb-6">
          <TabActionSlot.Provider value={bar}>
            <Page go={go} />
          </TabActionSlot.Provider>
        </main>
        <div className="sticky bottom-0 z-30">
          <div ref={setBar} className="bg-slate-100/95 px-4 py-3 backdrop-blur empty:hidden" />
          <nav aria-label="Tabs" className="pb-safe grid grid-cols-5 border-t border-slate-200 bg-white/95 backdrop-blur">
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
      </div>
    </SheetHost>
  )
}
