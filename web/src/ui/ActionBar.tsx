// The action bar (docs/design/interaction.md): the buttons pinned to the bottom of a page.
// Emphasis decides the style: the one action recommended now is the primary button, every other
// is a text button. Effect decides the position: actions that stay on the page sit above actions
// that leave it, so the way out is always the lowest button; within each group the primary comes
// first. A disabled primary says what it needs in its own label. The primary is filled blue, or
// filled green (`tone: 'go'`) only for the final Activate, or filled red (`tone: 'danger'`) only for
// the last step of a factory reset or a restore, and for a confirmation dialog's action (ConfirmDialog).
//
// An action that sends a request (ui/send.ts) is grayed out and does nothing while the page can't
// reach the router; once tapped, a spinner after its label says its request is pending, and the bar
// takes no other tap that sends until it is answered or has failed. An action that sends nothing,
// such as Done or Cancel, is `local`, as is any without `onClick`. An action the appliance would
// refuse is `ruledOut` (docs/design/interaction.md: Ruled out, not refused): grayed out the same
// way, doing nothing, with the reason as its tooltip and accessible description.
//
// An action a sheet offers in some states only, under controls pinned above the bar that must never
// move (a switch's Trust and Check settings, #170), is `away` in the others: drawn invisible, it
// holds its place, out of reach of taps and of assistive technology.
//
// A disabled action whose need is more than its label holds has it in one line under it (`note`):
// Activate, while another router hands out addresses on the LAN, names that router (#318).
import { Fragment } from 'react'
import { Spinner } from './Spinner'
import { blocked, useSend } from './send'
import { cx } from './cx'

export type Action = {
  label: string
  /** What a tap does. A promise is the request it sent: the button shows it pending until it settles. */
  onClick?: () => void | Promise<unknown>
  primary?: boolean
  /** It moves to another page, rather than acting on what is on this one. */
  leaves?: boolean
  disabled?: boolean
  /** Submits the form with this id, so that a password manager sees the form sent. */
  form?: string
  /** Its request is pending: for a button that submits a form, whose request the form sends. */
  pending?: boolean
  /** Why a tap is ruled out, in the appliance's words: it is grayed out and does nothing; `undefined` while it isn't. */
  ruledOut?: string
  /** It sends nothing to the appliance, so it works while the router can't be reached. */
  local?: boolean
  /** `go`: filled green, which only the final Activate is; `danger`: filled red, which only the last step of a factory reset or a restore is, and a confirmation dialog's action. */
  tone?: 'go' | 'danger'
  /** Not offered in this state: invisible, it holds its place, so the controls pinned above the bar never move. */
  away?: boolean
  /** One line under the button: what to do before it can be tapped. */
  note?: string
}

export function ActionBar({ actions }: { actions: Action[] }) {
  const { hint, pending, send } = useSend()
  const group = (leaves: boolean) => actions.filter((a) => !!a.leaves === leaves).sort((a, b) => Number(!!b.primary) - Number(!!a.primary))
  return (
    <div className="flex flex-col gap-2">
      {[...group(false), ...group(true)].map((a) => {
        const sends = !a.local && (!!a.onClick || !!a.form)
        const why = a.ruledOut ?? (sends ? hint : undefined)
        const busy = a.pending || pending === a.label
        return (
          <Fragment key={a.label}>
            <button
              type={a.form ? 'submit' : 'button'}
              form={a.form}
              disabled={a.disabled || a.away}
              aria-hidden={a.away || undefined}
              tabIndex={a.away ? -1 : undefined}
              {...blocked(why)}
              aria-busy={busy || undefined}
              // A button blurs after a tap, so no focus ring lingers on one that stays on screen.
              onClick={(e) => {
                e.currentTarget.blur()
                // Neither a form sent while the router can't be reached, nor one sent twice.
                if (why || (a.form && busy)) return e.preventDefault()
                if (!a.onClick) return
                if (sends) send(a.label, a.onClick)
                else void a.onClick()
              }}
              className={cx(
                'w-full font-semibold',
                a.away && 'invisible',
                a.primary
                  ? cx(
                      'min-h-14 rounded-2xl text-lg font-bold text-white disabled:bg-slate-300',
                      why ? 'cursor-not-allowed bg-slate-300' : a.tone === 'go' ? 'bg-emerald-600 active:bg-emerald-700' : a.tone === 'danger' ? 'bg-red-600 active:bg-red-700' : 'bg-blue-600 active:bg-blue-700',
                    )
                  : cx('min-h-11 rounded-xl text-blue-600 disabled:opacity-40', why ? 'cursor-not-allowed opacity-40' : 'active:bg-blue-50'),
              )}
            >
              {a.label}
              {busy && <Spinner className="ml-2" />}
            </button>
            {a.note && <p className="text-center text-sm text-amber-800">{a.note}</p>}
          </Fragment>
        )
      })}
    </div>
  )
}
