// Trust (#170), the primary at the foot of the sheet of a switch or an access point nobody trusted:
// "this is mine", so from then on the router reads it and answers its RADIUS requests. One reached by
// cable during setup is trusted from the moment the router finds it (#203), until the owner untrusts it
// (#208), so it is for one found from Activate on (#487), one reached over Wi-Fi, an extender or one
// behind it, and one the owner untrusted. Behind
// one nobody trusted yet it is greyed and says what it waits for ("Trust Office switch first", #175).
import { api, type Infrastructure } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

/** `blocker`: the switch or access point nobody trusted yet that `item` waits behind, if any. */
export function Trust({ item, blocker }: { item: Infrastructure; blocker?: Infrastructure }) {
  const { hint, pending, send } = useSend()
  const trust = () => write(api.PATCH('/api/v1/infrastructure/{id}', { params: { path: { id: item.id } }, body: { spec: { trusted: true } } }))
  return (
    <button
      type="button"
      disabled={!!blocker}
      {...blocked(blocker ? undefined : hint)}
      aria-busy={pending === 'trust' || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!blocker && !hint) send('trust', trust)
      }}
      className={cx('min-h-14 w-full rounded-2xl px-2 text-lg font-bold', blocker || hint ? 'bg-slate-200 text-slate-500' : 'bg-blue-600 text-white active:bg-blue-700')}
    >
      {blocker ? `Trust ${blocker.spec.name} first` : 'Trust'}
      {pending === 'trust' && <Spinner className="ml-2" />}
    </button>
  )
}
