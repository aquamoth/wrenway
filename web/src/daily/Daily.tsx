// The daily view: what an activated appliance opens on, grown from variant A of
// prototype/daily-phone-ui. Five tabs, Home, Family, Network, Devices and Settings, in a tab bar at
// the bottom of a phone's screen, and the bottom sheets any tab opens (ui/sheets.tsx).
//
// While a confirm window is open, or the page has lost the appliance, the banner lies over the top of
// every tab and sheet (confirm/; the app shows it, App.tsx).
//
// Each tab's page is a folder under pages/ and an entry in TABS. The tab shown is kept in the
// address (`#family`), so a reload stays on it, and the browser's Back returns to the one before
// (ui/back.ts). A page scrolls, but one that `fills` the screen (the Network tab's map) gets the
// height between the top and the tab bar, and nothing scrolls.
import { useEffect, useState, type ComponentType } from 'react'
import { HomeTab } from '../pages/home/HomeTab'
import { FamilyTab } from '../pages/family/FamilyTab'
import { NetworkTab } from '../pages/network/NetworkTab'
import { DevicesTab } from '../pages/devices/DevicesTab'
import { SettingsTab } from '../pages/settings/SettingsTab'
import { ConfirmWhenReached } from '../confirm/confirm'
import { visit } from '../ui/back'
import { cx } from '../ui/cx'
import { SheetHost } from '../ui/sheets'
import type { TabId, TabProps } from './tab'

const TABS: { id: TabId; label: string; icon: string; Page: ComponentType<TabProps>; fills?: boolean }[] = [
  { id: 'home', label: 'Home', icon: '🏠', Page: HomeTab },
  { id: 'family', label: 'Family', icon: '👪', Page: FamilyTab },
  { id: 'network', label: 'Network', icon: '📶', Page: NetworkTab, fills: true },
  { id: 'devices', label: 'Devices', icon: '📱', Page: DevicesTab },
  { id: 'settings', label: 'Settings', icon: '⚙️', Page: SettingsTab },
]

/** The tab the address names, or the first. */
const tabInAddress = () => TABS.find((t) => `#${t.id}` === location.hash) ?? TABS[0]

export function Daily() {
  const [current, setCurrent] = useState(tabInAddress)
  const go = (id: TabId) => {
    const tab = TABS.find((t) => t.id === id) ?? TABS[0]
    // The tab already shown only scrolls to its top: nothing to go back to.
    if (tab.id !== current.id) visit(`#${tab.id}`, () => setCurrent(tab))
    window.scrollTo(0, 0)
  }
  useEffect(() => {
    const onPopState = () => setCurrent(tabInAddress())
    window.addEventListener('popstate', onPopState)
    return () => window.removeEventListener('popstate', onPopState)
  }, [])
  const { Page, fills } = current
  return (
    <SheetHost>
      <ConfirmWhenReached />
      {/* The tab bar sticks to the bottom of the screen, but keeps its room: nothing ends up under it. */}
      <div className={cx('flex flex-col', fills ? 'h-dvh overflow-hidden' : 'min-h-dvh')}>
        <main className={cx('pt-safe mx-auto w-full max-w-3xl flex-1 px-4', fills ? 'flex min-h-0 flex-col' : 'pb-6')}>
          <Page go={go} />
        </main>
        <div className="sticky bottom-0 z-30">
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
