// Steps from one level of the home to the next, over the map's corner (#519): up, down, and which one it is.
import { cx } from '../../ui/cx'

/** The lowest and the highest level there is (`LEVELS` in crates/core/src/floor_plans/mod.rs). */
const MOST = 99

/** `levels` are those it goes to, from the lowest; every one where it isn't given. */
export function LevelPicker({ level, levels, onChange }: { level: number; levels?: number[]; onChange: (level: number) => void }) {
  const up = levels ? levels.find((l) => l > level) : level < MOST ? level + 1 : undefined
  const down = levels ? levels.filter((l) => l < level).at(-1) : level > -MOST ? level - 1 : undefined
  return (
    <div role="group" aria-label="Level" className="absolute top-3 right-3 flex items-center overflow-hidden rounded-full bg-white shadow-md">
      <Step label="Down" d="M6 9l6 6 6-6" to={down} onChange={onChange} />
      <p role="status" className="w-16 text-center font-semibold tabular-nums">
        {level === 0 ? 'Ground' : level < 0 ? `−${-level}` : level}
      </p>
      <Step label="Up" d="M6 15l6-6 6 6" to={up} onChange={onChange} />
    </div>
  )
}

function Step({ label, d, to, onChange }: { label: string; d: string; to: number | undefined; onChange: (level: number) => void }) {
  return (
    <button type="button" aria-label={label} disabled={to === undefined} onClick={() => onChange(to!)} className={cx('flex size-11 items-center justify-center', to === undefined ? 'text-slate-300' : 'text-blue-600 active:bg-slate-50')}>
      <svg viewBox="0 0 24 24" className="size-6" fill="none" stroke="currentColor" strokeWidth={2.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d={d} />
      </svg>
    </button>
  )
}
