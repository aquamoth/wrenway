// A switch's or an access point's Trust and Check settings, side by side at the foot of its sheet
// (#170, settled in the #161 prototype). Trust comes first: "this is mine", so from then on the router
// reads it and answers its RADIUS requests. Then the owner sets it up by hand, and Check settings
// confirms that setup. Both buttons keep their places through every state, and each shows its own
// state in itself, never in a line that comes and goes:
//
// - Trust is the primary until it is trusted, then a greyed "Trusted ✓". Behind a switch or an
//   access point nobody trusted yet it is greyed and says what it waits for ("Trust Office switch
//   first").
// - Check settings is greyed until it is trusted, ruled out in the appliance's words (it refuses
//   `not_trusted`). Then it is the primary, shows a spinner while the router reads it, and says how it
//   went: "Settings OK ✓", outlined green, or "Check again · …", outlined orange, with a word or two
//   of why (`checkFailed`): no answer, another device, public on, or can write (#194); the port whose
//   VLANs differ from the steps ("port 10"), or the VLAN its management is still to move onto ("VLAN
//   99", #199), since the check covers every step the router can read back. The full why, with what
//   to do, goes to the notification bar after a check that failed. A tap checks again.
//
// Like every control that sends, both are greyed while the page can't reach the router (ui/send.ts).
import { api, type Infrastructure } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { refuse } from '../ui/Refusal'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { checkFailed } from './trust'

const BUTTON = 'min-h-14 rounded-2xl px-2 font-bold leading-tight'
const FILLED = 'bg-blue-600 text-white active:bg-blue-700'
const GREYED = 'bg-slate-200 text-slate-500'

/** `blocker`: the switch or access point nobody trusted yet that `item` waits behind, if any. */
export function TrustBar({ item, blocker }: { item: Infrastructure; blocker?: Infrastructure }) {
  const { hint, pending, send } = useSend()
  const trusted = !!item.spec.trusted
  const path = { params: { path: { id: item.id } } }
  const trust = () => write(api.PATCH('/api/v1/infrastructure/{id}', { ...path, body: { spec: { trusted: true } } }))
  const check = async () => {
    const { data } = await write(api.POST('/api/v1/infrastructure/{id}/check', path))
    const why = data?.status.check === 'failed' ? data.status.check_failure?.why : undefined
    if (why) refuse(why)
  }

  const canTrust = !trusted && !blocker
  const checking = pending === 'check'
  const outcome = trusted && !checking ? item.status.check : undefined
  // Ruled out before trust, in the appliance's words; greyed like the rest while the router can't be reached.
  const checkWhy = trusted ? hint : `"${item.spec.name}" isn't trusted yet: trust it first, then check its settings.`
  return (
    <div className="grid grid-cols-2 gap-3">
      <button
        type="button"
        disabled={!canTrust}
        {...blocked(canTrust ? hint : undefined)}
        aria-busy={pending === 'trust' || undefined}
        onClick={(e) => {
          e.currentTarget.blur()
          if (canTrust && !hint) send('trust', trust)
        }}
        className={cx(BUTTON, canTrust && !hint ? cx(FILLED, 'text-lg') : GREYED, blocker && !trusted && 'text-sm')}
      >
        {trusted ? 'Trusted ✓' : blocker ? `Trust ${blocker.spec.name} first` : 'Trust'}
        {pending === 'trust' && <Spinner className="ml-2" />}
      </button>
      <button
        type="button"
        {...blocked(checkWhy)}
        aria-busy={checking || undefined}
        onClick={(e) => {
          e.currentTarget.blur()
          if (!checkWhy) send('check', check)
        }}
        className={cx(
          BUTTON,
          checkWhy
            ? cx(GREYED, 'cursor-not-allowed', !trusted && 'text-slate-400')
            : outcome === 'passed'
              ? 'bg-white text-emerald-700 ring-2 ring-emerald-500 ring-inset active:bg-emerald-50'
              : outcome === 'failed'
                ? 'bg-white text-orange-700 ring-2 ring-orange-500 ring-inset active:bg-orange-50'
                : FILLED,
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
    </div>
  )
}
