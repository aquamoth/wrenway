// What a tab of the daily view is called by, what its page gets, and how a tab puts its buttons in
// an action bar pinned above the tab bar.
import { createContext, useContext } from 'react'
import { createPortal } from 'react-dom'
import { ActionBar, type Action } from '../ui/ActionBar'

/** The daily view's tabs, by id, in the order of the tab bar. */
export type TabId = 'home' | 'family' | 'network' | 'devices' | 'settings'

export type TabProps = {
  /** Shows another tab, such as from a card on the Home tab. */
  go: (tab: TabId) => void
}

/** Where a tab's action bar goes: above the tab bar, so it stays at the bottom of the screen. */
export const TabActionSlot = createContext<HTMLElement | null>(null)

/** A tab's buttons, in an action bar pinned above the tab bar. */
export function TabActions({ actions }: { actions: Action[] }) {
  const slot = useContext(TabActionSlot)
  if (!slot) return null
  return createPortal(
    <div className="mx-auto w-full max-w-3xl">
      <ActionBar actions={actions} />
    </div>,
    slot,
  )
}
