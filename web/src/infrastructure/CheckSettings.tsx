// The two buttons at the foot of the hand-setup steps (HandSetupSheet, #170): Open settings, the
// device's own settings page, at its address now, in a new tab, where the owner signs in and sets it
// up by hand; and Check settings beside it. Both keep their places throughout, and each shows its own
// state in itself, never in a line that comes and goes. With no address yet, Open settings is greyed,
// and says why on hover.
//
// Check settings is the primary, shows a spinner while the router reads the device, and says how it
// went: "Settings OK ✓", outlined green, or "Check again · …", outlined orange, with a word or two of
// why (`checkFailed`): no answer, another device, public on, or can write (#194); the port whose VLANs
// differ from the steps ("port 10"), or the VLAN its management is still to move onto ("VLAN 99",
// #199), since the check covers every step the router can read back. The full why, with what to do,
// goes to the notification bar after a check that failed. A tap checks again.
//
// Like every control that sends, Check settings is greyed while the page can't reach the router
// (ui/send.ts). Open settings sends nothing to the router, so it stays.
import { api, type Infrastructure } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { refuse } from '../ui/Refusal'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { checkFailed, settingsPage } from './trust'

const BUTTON = 'min-h-14 w-full rounded-2xl px-2 font-bold leading-tight'
const GREYED = 'cursor-not-allowed bg-slate-200 text-slate-500'

export function CheckSettings({ item }: { item: Infrastructure }) {
  const { hint, pending, send } = useSend()
  const check = async () => {
    const { data } = await write(api.POST('/api/v1/infrastructure/{id}/check', { params: { path: { id: item.id } } }))
    const why = data?.status.check === 'failed' ? data.status.check_failure?.why : undefined
    if (why) refuse(why)
  }
  const checking = pending === 'check'
  const outcome = checking ? undefined : item.status.check
  return (
    <button
      type="button"
      {...blocked(hint)}
      aria-busy={checking || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!hint) send('check', check)
      }}
      className={cx(
        BUTTON,
        hint
          ? GREYED
          : outcome === 'passed'
            ? 'bg-white text-emerald-700 ring-2 ring-emerald-500 ring-inset active:bg-emerald-50'
            : outcome === 'failed'
              ? 'bg-white text-orange-700 ring-2 ring-orange-500 ring-inset active:bg-orange-50'
              : 'bg-blue-600 text-white active:bg-blue-700',
      )}
    >
      {checking ? (
        <>
          Checking
          <Spinner className="ml-2" />
        </>
      ) : outcome === 'passed' ? (
        'Settings OK ✓'
      ) : outcome === 'failed' ? (
        `Check again · ${checkFailed(item)}`
      ) : (
        'Check settings'
      )}
    </button>
  )
}

export function OpenSettings({ item }: { item: Infrastructure }) {
  const page = settingsPage(item)
  if (!page) {
    return (
      <button type="button" {...blocked(`"${item.spec.name}" has no address yet: its settings page opens once it has one.`)} className={cx(BUTTON, GREYED)}>
        Open settings
      </button>
    )
  }
  return (
    <a href={page} target="_blank" rel="noopener noreferrer" title={page} className={cx(BUTTON, 'flex items-center justify-center bg-white text-center text-blue-700 ring-2 ring-blue-600 ring-inset active:bg-blue-50')}>
      Open settings
    </a>
  )
}
