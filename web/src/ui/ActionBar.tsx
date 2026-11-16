// The action bar (docs/design/interaction.md): the buttons pinned to the bottom of a page.
// Emphasis decides the style: the one action recommended now is the primary button, every other
// is a text button. Effect decides the position: actions that stay on the page sit above actions
// that leave it, so the way out is always the lowest button; within each group the primary comes
// first. A disabled primary says what it needs in its own label. The primary is filled blue, or
// filled green (`tone: 'go'`) only for the final Activate.
import { cx } from './cx'

export type Action = {
  label: string
  onClick?: () => void
  primary?: boolean
  /** It moves to another page, rather than acting on what is on this one. */
  leaves?: boolean
  disabled?: boolean
  /** Submits the form with this id, so that a password manager sees the form sent. */
  form?: string
  /** `go`: filled green, which only the final Activate is. */
  tone?: 'go'
}

export function ActionBar({ actions }: { actions: Action[] }) {
  const group = (leaves: boolean) => actions.filter((a) => !!a.leaves === leaves).sort((a, b) => Number(!!b.primary) - Number(!!a.primary))
  return (
    <div className="flex flex-col gap-2">
      {[...group(false), ...group(true)].map((a) => (
        <button
          key={a.label}
          type={a.form ? 'submit' : 'button'}
          form={a.form}
          disabled={a.disabled}
          // A button blurs after a tap, so no focus ring lingers on one that stays on screen.
          onClick={(e) => {
            e.currentTarget.blur()
            a.onClick?.()
          }}
          className={cx(
            'w-full font-semibold',
            a.primary
              ? cx('min-h-14 rounded-2xl text-lg font-bold text-white disabled:bg-slate-300', a.tone === 'go' ? 'bg-emerald-600 active:bg-emerald-700' : 'bg-blue-600 active:bg-blue-700')
              : 'min-h-11 rounded-xl text-blue-600 active:bg-blue-50 disabled:opacity-40',
          )}
        >
          {a.label}
        </button>
      ))}
    </div>
  )
}
