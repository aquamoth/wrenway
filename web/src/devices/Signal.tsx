// A Wi-Fi signal in a sheet's row, as the map's badge shows it (#155, #173): four bars, filled by
// strength (green, amber, red), and the dBm.
import { BAR_COLOUR, bars, dbmText } from './signal'

export function Signal({ dbm }: { dbm: number }) {
  const n = bars(dbm)
  const text = dbmText(dbm)
  return (
    <span role="img" aria-label={`Signal ${text}`} className="inline-flex shrink-0 items-center gap-1.5 text-sm text-slate-600">
      <span className="inline-flex items-end gap-0.5" aria-hidden="true">
        {[0, 1, 2, 3].map((i) => (
          <span key={i} className="w-1 rounded-sm" style={{ height: 5 + i * 3, background: i < n ? BAR_COLOUR[n] : '#cbd5e1' }} />
        ))}
      </span>
      <span aria-hidden="true">{text}</span>
    </span>
  )
}
