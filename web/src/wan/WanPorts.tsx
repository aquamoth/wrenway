// What the home's internet comes over: the box's ports, where the owner makes any port the WAN by
// hand, with a cable in it or not, and beside them (#507) mobile internet, for a home with no internet
// cable, whose every port is its own, and none at all, which is asked about first: the home loses its
// internet. A tap on any other applies at once; one the appliance refused is
// outlined red, with its one line under them, such as the port the device driving setup is on (#355).
// While the page can't reach the router they are grayed out and do nothing; a tapped one shows a
// spinner in place of its name until the appliance has answered (ui/send.ts). On the Internet's sheet,
// on Ready and on Home (#488).
//
// The home's connections (`connections` in internet.ts) are outlined, green for the one in use and blue
// for the others, each with a globe and, once there are several, its number in the order they are used:
// the one the owner chose is 1, a phone that stands in for it 2.
import { useState, type ReactNode } from 'react'
import { api, isUnreachable, type Wan } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import { Icon } from '../icons/Icon'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { INTERNET_ICON, markOf, MOBILE_ICON, mobilePhone, noPort, OFFLINE_ICON, type Marked } from './internet'

/** What asks for the internet port, wherever the appliance knows none of its ports as that one. */
export const CHOOSE_PORT = 'Choose the port for the internet cable.'

/** Whether the appliance knows none of its ports as the internet's: none was found or chosen, or a restored file named one this box doesn't have. */
export const portUnknown = (wan: Wan) => !wan.status.checking && !noPort(wan) && !wan.status.ports.includes(wan.spec.port ?? -1)

const MOBILE = 'mobile'
const OFFLINE = 'offline'

/** What a choice sets. */
type Spec = { port: number } | { mobile: true } | { offline: true }

/** The ports, mobile internet and no internet, named by the element with the id `labelledBy`. */
export function WanPorts({ wan, labelledBy }: { wan: Wan; labelledBy: string }) {
  const [refused, setRefused] = useState<{ choice: string; message: string } | null>(null)
  const [asking, setAsking] = useState(false)
  const { hint, pending, send } = useSend()
  const choose = async (choice: string, spec: Spec) => {
    setRefused(null)
    // The choice outlined red says the appliance refused it; the client's words for a request that
    // didn't get through go over the screen, since it is not the port's fault.
    const { refusal } = await write(api.PATCH('/api/v1/wans/{id}', { params: { path: { id: wan.id } }, body: { spec } }), IN_PLACE)
    if (refusal && !isUnreachable(refusal)) setRefused({ choice, message: refusal.message })
  }
  const phone = mobilePhone(wan)
  const of = (choice: string, spec: Spec) => ({ why: hint, pending: pending === choice, refused: refused?.choice === choice, onChoose: () => send(choice, () => choose(choice, spec)) })
  const none = of(OFFLINE, { offline: true })
  return (
    <>
      <div role="radiogroup" aria-labelledby={labelledBy} className="grid grid-cols-4 gap-x-2 gap-y-3">
        {wan.status.ports.map((port) => {
          const chosen = port === wan.spec.port
          return (
            <Choice key={port} label={`Port ${port}`} name={port} chosen={chosen} mark={chosen ? markOf(wan) : undefined} {...of(String(port), { port })}>
              <span className="mt-auto mb-1 h-3 w-6 rounded-sm bg-current" />
            </Choice>
          )
        })}
        <Choice label="Mobile internet" name="Mobile" chosen={wan.spec.mobile} mark={phone && markOf(wan, phone)} {...of(MOBILE, { mobile: true })}>
          <Icon name={MOBILE_ICON} fallback={MOBILE_ICON} size={28} />
        </Choice>
        <Choice label="No internet" name="None" chosen={wan.spec.offline} mark={undefined} {...none} onChoose={() => !wan.spec.offline && setAsking(true)}>
          <Icon name={OFFLINE_ICON} fallback={OFFLINE_ICON} size={26} />
        </Choice>
      </div>
      <ConfirmDialog
        open={asking}
        title="Go without internet?"
        action="Go without"
        onConfirm={() => {
          setAsking(false)
          none.onChoose()
        }}
        onCancel={() => setAsking(false)}
      >
        Nothing at home reaches the internet until you choose a port or Mobile again.
      </ConfirmDialog>
      {refused && <p role="alert" className="mt-2 px-1 text-sm text-red-600">{refused.message}</p>}
    </>
  )
}

/** One of them: a port, drawn as its socket, mobile internet as its signal or none as a globe crossed out, with its name under it. */
function Choice({ label, name, chosen, mark, refused, why, pending, onChoose, children }: {
  label: string
  name: ReactNode
  chosen: boolean
  /** How it is marked, where it is one of the home's connections. */
  mark: Marked | undefined
  refused: boolean
  /** Why a tap does nothing now, if it doesn't. */
  why: string | undefined
  /** Its request is on its way. */
  pending: boolean
  onChoose: () => void
  children: ReactNode
}) {
  const look = mark?.inUse ? { ring: 'ring-emerald-600', socket: 'border-emerald-600 bg-emerald-50 text-emerald-600', text: 'text-emerald-700', badge: 'bg-emerald-600' }
    : chosen || mark ? { ring: 'ring-blue-600', socket: 'border-blue-600 bg-blue-50 text-blue-600', text: 'text-blue-700', badge: 'bg-blue-600' }
    : { ring: 'ring-transparent', socket: 'border-slate-300 text-slate-700', text: 'text-slate-600' }
  return (
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      aria-label={label}
      aria-description={mark && [`Internet ${mark.number ?? ''}`.trim(), mark.inUse && 'in use'].filter(Boolean).join(', ')}
      {...blocked(why)}
      aria-busy={pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!why) onChoose()
      }}
      className={cx('relative flex flex-col items-center gap-1 rounded-xl bg-white py-2 shadow-sm ring-2', refused ? 'ring-red-500' : look.ring, why && 'cursor-not-allowed opacity-40')}
    >
      <span className={cx('flex h-10 w-12 items-center justify-center rounded-md border-2', look.socket)} aria-hidden="true">{children}</span>
      <span className={cx('text-sm font-semibold', look.text)}>{pending ? <Spinner /> : name}</span>
      {mark && (
        <span aria-hidden="true" className={cx('absolute -top-2 -right-1 flex h-5 items-center gap-0.5 rounded-full px-1 text-xs font-bold text-white', look.badge)}>
          <Icon name={INTERNET_ICON} fallback={INTERNET_ICON} size={13} />
          {mark.number}
        </span>
      )}
    </button>
  )
}
