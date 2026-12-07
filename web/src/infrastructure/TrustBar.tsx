// The bar at the foot of a switch's or an access point's sheet (#170, settled in the #161 prototype):
// two buttons side by side, the first for getting it set up, Check settings beside it. Both keep
// their places through every state, and each shows its own state in itself, never in a line that
// comes and goes:
//
// - **Reached by cable** it is trusted from the moment the router finds it (#203), until the owner
//   untrusts it (#208), so the first is Open settings: its own settings page, at its address now, in
//   a new tab, where the owner signs in and sets it up by hand. With no address yet it is greyed, and
//   says why on hover.
// - **Reached over Wi-Fi** (an extender, or one behind it), or **untrusted** by the owner from the
//   sheet's action bar (#208), it waits for the owner's Trust: "this is mine", so from then on the
//   router reads it and answers its RADIUS requests. Trust is the primary until it is trusted, then a
//   greyed "Trusted ✓" (one reached by cable gets Open settings back instead). Behind a switch or an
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
// Like every control that sends, Trust and Check settings are greyed while the page can't reach the
// router (ui/send.ts). Open settings sends nothing to the router, so it stays.
import { api, type Infrastructure } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { refuse } from '../ui/Refusal'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { checkFailed, settingsPage, offersTrust } from './trust'

const BUTTON = 'min-h-14 rounded-2xl px-2 font-bold leading-tight'
const FILLED = 'bg-blue-600 text-white active:bg-blue-700'
const GREYED = 'bg-slate-200 text-slate-500'
const OUTLINED = 'bg-white text-blue-700 ring-2 ring-blue-600 ring-inset active:bg-blue-50'

/** `blocker`: the switch or access point nobody trusted yet that `item` waits behind, if any. */
export function TrustBar({ item, blocker }: { item: Infrastructure; blocker?: Infrastructure }) {
  const { hint, pending, send } = useSend()
  const trusted = !!item.spec.trusted
  const path = { params: { path: { id: item.id } } }
  const check = async () => {
    const { data } = await write(api.POST('/api/v1/infrastructure/{id}/check', path))
    const why = data?.status.check === 'failed' ? data.status.check_failure?.why : undefined
    if (why) refuse(why)
  }

  const checking = pending === 'check'
  const outcome = trusted && !checking ? item.status.check : undefined
  // Ruled out before trust, in the appliance's words; greyed like the rest while the router can't be reached.
  const checkWhy = trusted ? hint : `"${item.spec.name}" isn't trusted yet: trust it first, then check its settings.`
  return (
    <div className="grid grid-cols-2 gap-3">
      {offersTrust(item) ? <Trust item={item} blocker={blocker} hint={hint} pending={pending === 'trust'} send={send} /> : <OpenSettings item={item} />}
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

/** Trust, for one reached over Wi-Fi or untrusted by the owner: the primary until it is trusted, greyed while it waits behind `blocker`. */
function Trust({ item, blocker, hint, pending, send }: { item: Infrastructure; blocker?: Infrastructure; hint?: string; pending: boolean; send: ReturnType<typeof useSend>['send'] }) {
  const trusted = !!item.spec.trusted
  const canTrust = !trusted && !blocker
  const trust = () => write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec: { trusted: true } } }))
  return (
    <button
      type="button"
      disabled={!canTrust}
      {...blocked(canTrust ? hint : undefined)}
      aria-busy={pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (canTrust && !hint) send('trust', trust)
      }}
      className={cx(BUTTON, canTrust && !hint ? cx(FILLED, 'text-lg') : GREYED, blocker && !trusted && 'text-sm')}
    >
      {trusted ? 'Trusted ✓' : blocker ? `Trust ${blocker.spec.name} first` : 'Trust'}
      {pending && <Spinner className="ml-2" />}
    </button>
  )
}

/** Open settings, for one reached by cable: its own settings page, at its address now, in a new tab; greyed while it has no address. */
export function OpenSettings({ item }: { item: Infrastructure }) {
  const page = settingsPage(item)
  if (!page) {
    return (
      <button type="button" {...blocked(`"${item.spec.name}" has no address yet: its settings page opens once it has one.`)} className={cx(BUTTON, GREYED, 'cursor-not-allowed text-slate-400')}>
        Open settings
      </button>
    )
  }
  return (
    <a href={page} target="_blank" rel="noopener noreferrer" title={page} className={cx(BUTTON, OUTLINED, 'flex items-center justify-center text-center')}>
      Open settings
    </a>
  )
}
