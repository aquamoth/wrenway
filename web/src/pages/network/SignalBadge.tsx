// A Wi-Fi device's signal, on its wire just above its icon (#140, #155): four bars and the dBm its
// access point hears it at. The bars and their colour are the signal's state: green at three bars or
// four, amber at two, red at one (bars(), signal.ts).
import { cx } from '../../ui/cx'
import { bars, dbmText } from '../../devices/signal'
import { SIGNAL } from './layout'

const COLOUR = { 4: 'bg-emerald-600', 3: 'bg-emerald-600', 2: 'bg-amber-500', 1: 'bg-red-600' } as const

export function SignalBadge({ dbm }: { dbm: number }) {
  const n = bars(dbm)
  const text = dbmText(dbm)
  return (
    <span
      role="img"
      aria-label={`Signal ${text}`}
      className="absolute flex items-center justify-center gap-1 rounded-full border border-sky-200 bg-white"
      style={{ left: SIGNAL.left, top: SIGNAL.top, width: SIGNAL.w, height: SIGNAL.h }}
    >
      <span className="flex h-2.5 items-end gap-px" aria-hidden="true">
        {[1, 2, 3, 4].map((i) => (
          <span key={i} className={cx('w-[3px] rounded-[1px]', i <= n ? COLOUR[n] : 'bg-slate-300')} style={{ height: `${i * 25}%` }} />
        ))}
      </span>
      <span className="text-[9px] leading-none text-slate-700 tabular-nums" aria-hidden="true">
        {text}
      </span>
    </span>
  )
}
