// What a tab of the daily view is called by, and what its page gets.

/** The daily view's tabs, by id, in the order of the tab bar. */
export type TabId = 'home' | 'family' | 'network' | 'devices' | 'settings'

export type TabProps = {
  /** Shows another tab, such as from a card on the Home tab. */
  go: (tab: TabId) => void
}
