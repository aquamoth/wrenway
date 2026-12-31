// What the home's internet comes over, in the order it is used: one of the box's ports, with a cable in
// it or not, and then mobile internet (#507). Each is on or off by itself, and a tap turns it on or off
// at once. The box has one internet port, so another one takes its place. Every port belongs to the home
// while none is on. Turning the last one off leaves the home without internet, so that is asked about
// first. One the appliance refused is
// outlined red, with its one line under them, such as the port the device driving setup is on (#355).
// While the page can't reach the router they are grayed out and do nothing; a tapped one shows a
// spinner in place of its name until the appliance has answered (ui/send.ts). On the Internet's sheet,
// on Ready and on Home (#488).
//
// Those that are on are outlined, green for the one in use, red for one that should have internet and has
// none, and blue for one that waits, each with a globe and, where both are on, its number in the order.
import { useState, type ReactNode } from 'react'
import { api, isUnreachable, type Schemas, type Wan } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import { Icon } from '../icons/Icon'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { down, INTERNET_ICON, markOf, MOBILE_ICON, mobileBroken, phoneInUse } from './internet'

/** What asks for the internet port, wherever the appliance knows none of its ports as that one. */
export const CHOOSE_PORT = 'Choose the port for the internet cable.'

/** What going without internet means, wherever the owner is asked whether to. */
export const NOTHING_REACHES_IT = 'Nothing at home reaches the internet until you choose a port or Mobile.'

/** Whether the appliance knows none of its ports as the internet's: none was found or chosen, or a restored file named one this box doesn't have. */
export const portUnknown = ({ spec, status }: Wan) => !status.checking && (spec.port == null ? spec.mobile == null : !status.ports.includes(spec.port))

const MOBILE = 'mobile'

/** The ports and mobile internet, named by the element with the id `labelledBy`. */
export function WanPorts({ wan, labelledBy }: { wan: Wan; labelledBy: string }) {
  const [refused, setRefused] = useState<{ choice: string; message: string } | null>(null)
  // The last one that is on was tapped: it stays on until the owner has said to go without internet.
  const [last, setLast] = useState<string | null>(null)
  const { hint, pending, send } = useSend()
  const set = (choice: string, spec: Schemas['WanSpecPatch']) =>
    send(choice, async () => {
      setRefused(null)
      // The one outlined red says the appliance refused it; the client's words for a request that
      // didn't get through go over the screen, since it is not the port's fault.
      const { refusal } = await write(api.PATCH('/api/v1/wans/{id}', { params: { path: { id: wan.id } }, body: { spec } }), IN_PLACE)
      if (refusal && !isUnreachable(refusal)) setRefused({ choice, message: refusal.message })
    })
  const unknown = portUnknown(wan)
  const port = unknown ? null : wan.spec.port
  const mobile = !unknown && !!wan.spec.mobile
  const both = port != null && mobile
  const of = (choice: string, on: boolean, spec: Schemas['WanSpecPatch']) => ({
    on, why: hint, pending: pending === choice, refused: refused?.choice === choice, onToggle: () => (on && !both ? setLast(choice) : set(choice, spec)),
  })
  return (
    <>
      <div role="group" aria-labelledby={labelledBy} className="grid grid-cols-4 gap-x-2 gap-y-3">
        {wan.status.ports.map((p) => (
          <Toggle key={p} label={`Port ${p}`} name={p} inUse={!!markOf(wan)?.inUse} broken={down(wan)} number={both ? 1 : undefined} {...of(String(p), p === port, { port: p === port ? null : p })}>
            <span className="mt-auto mb-1 h-3 w-6 rounded-sm bg-current" />
          </Toggle>
        ))}
        <Toggle label="Mobile internet" name="Mobile" inUse={!!phoneInUse(wan)?.internet} broken={mobileBroken(wan)} number={both ? 2 : undefined} {...of(MOBILE, mobile, { mobile: !mobile })}>
          <Icon name={MOBILE_ICON} fallback={MOBILE_ICON} size={28} />
        </Toggle>
      </div>
      <ConfirmDialog
        open={last !== null}
        title="Go without internet?"
        action="Go without"
        onConfirm={() => {
          setLast(null)
          if (last) set(last, { port: null, mobile: false })
        }}
        onCancel={() => setLast(null)}
      >
        {NOTHING_REACHES_IT}
      </ConfirmDialog>
      {refused && <p role="alert" className="mt-2 px-1 text-sm text-red-600">{refused.message}</p>}
    </>
  )
}

/** One of them: a port, drawn as its socket, or mobile internet as its signal, with its name under it. */
function Toggle({ label, name, on, inUse, broken, number, refused, why, pending, onToggle, children }: {
  label: string
  name: ReactNode
  on: boolean
  /** Whether the internet goes over it now. */
  inUse: boolean
  /** Whether it should have internet and has none. */
  broken: boolean
  /** Its number in the order they are used, where there are two. */
  number: number | undefined
  refused: boolean
  /** Why a tap does nothing now, if it doesn't. */
  why: string | undefined
  /** Its request is on its way. */
  pending: boolean
  onToggle: () => void
  children: ReactNode
}) {
  const look = !on ? { ring: 'ring-transparent', socket: 'border-slate-300 text-slate-700', text: 'text-slate-600' }
    : inUse ? { ring: 'ring-emerald-600', socket: 'border-emerald-600 bg-emerald-50 text-emerald-600', text: 'text-emerald-700', badge: 'bg-emerald-600' }
    : broken ? { ring: 'ring-red-600', socket: 'border-red-600 bg-red-50 text-red-600', text: 'text-red-700', badge: 'bg-red-600' }
    : { ring: 'ring-blue-600', socket: 'border-blue-600 bg-blue-50 text-blue-600', text: 'text-blue-700', badge: 'bg-blue-600' }
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={on}
      aria-label={label}
      aria-description={on ? [`Internet ${number ?? ''}`.trim(), inUse && 'in use', !inUse && broken && 'no internet'].filter(Boolean).join(', ') : undefined}
      {...blocked(why)}
      aria-busy={pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!why) onToggle()
      }}
      className={cx('relative flex flex-col items-center gap-1 rounded-xl bg-white py-2 shadow-sm ring-2', refused ? 'ring-red-500' : look.ring, why && 'cursor-not-allowed opacity-40')}
    >
      <span className={cx('flex h-10 w-12 items-center justify-center rounded-md border-2', look.socket)} aria-hidden="true">{children}</span>
      <span className={cx('text-sm font-semibold', look.text)}>{pending ? <Spinner /> : name}</span>
      {on && (
        <span aria-hidden="true" className={cx('absolute -top-2 -right-1 flex h-5 items-center gap-0.5 rounded-full px-1 text-xs font-bold text-white', look.badge)}>
          <Icon name={INTERNET_ICON} fallback={INTERNET_ICON} size={13} />
          {number}
        </span>
      )}
    </button>
  )
}
