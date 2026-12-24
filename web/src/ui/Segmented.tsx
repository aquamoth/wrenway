// A choice between a few, side by side, one always chosen, set at a tap: the unit traffic is shown in,
// how far back a chart goes. A `small` one shares its line with others, as over a chart.
import { cx } from './cx'
import { blocked } from './send'

export function Segmented<T extends string>({ options, value, onChange, small = false, hint, ...label }: { options: readonly T[]; value: T; onChange: (value: T) => void; small?: boolean; /** Why a tap is ruled out, if it is: it is grayed out. */ hint?: string; 'aria-label'?: string; 'aria-labelledby'?: string }) {
  return (
    <div role="group" {...label} className={cx('flex w-fit rounded-xl bg-slate-200 p-1', hint && 'opacity-40')}>
      {options.map((option) => (
        <button
          key={option}
          type="button"
          aria-pressed={value === option}
          {...blocked(hint)}
          onClick={() => !hint && onChange(option)}
          className={cx('rounded-lg text-sm font-semibold', small ? 'min-h-9 px-2' : 'min-h-10 px-3', value === option ? 'bg-white shadow-sm' : 'text-slate-600')}
        >
          {option}
        </button>
      ))}
    </div>
  )
}
