// The Home tab's tile for the history: every change made since Activate, newest first, in a bottom
// sheet. Variant A of prototype/daily-phone-ui has no place for it, so it is a tile beside the others,
// the least it can add to the daily view.
import { useOpenSheet } from '../../daily/sheets'
import { HistorySheet } from '../../revisions/HistorySheet'
import { Tile } from './Card'

export function HistoryTile() {
  const openSheet = useOpenSheet()
  return <Tile icon="🕘" label="History" onClick={() => openSheet((sheet) => <HistorySheet {...sheet} />)} />
}
