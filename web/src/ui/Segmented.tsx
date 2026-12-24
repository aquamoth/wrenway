// A choice between a few, side by side, one always chosen, set at a tap: the unit traffic is shown in,
// how far back a chart goes. A `small` one shares its line with others, as over a chart.
import { cx } from './cx'

export function Segmented<T extends string>({ options, value, onChange, small = false, ...label }: { options: readonly T[]; value: T; onChange: (value: T) => void; small?: boolean; 'aria-label'?: string; 'aria-labelledby'?: string }) {
  return (
    <div role="group" {...label} className="flex w-fit rounded-xl bg-slate-200 p-1">
      {options.map((option) => (
        <button
          key={option}
          type="button"
          aria-pressed={value === option}
          onClick={() => onChange(option)}
          className={cx('rounded-lg text-sm font-semibold', small ? 'min-h-9 px-2' : 'min-h-10 px-3', value === option ? 'bg-white shadow-sm' : 'text-slate-600')}
        >
          {option}
        </button>
      ))}
    </div>
  )
}
