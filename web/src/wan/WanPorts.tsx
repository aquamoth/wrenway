// The box's ports, where the owner makes any port the WAN by hand, with a cable in it or not. A tap
// on a port applies at once; the chosen port is the one drawn in blue, and a port the appliance
// refused is outlined red, with its one line under the ports, such as the port the device driving
// setup is on (#355). While the page can't reach the router the ports are grayed out and do nothing;
// a tapped port shows a spinner under its socket, in place of its number, until the appliance has
// answered (ui/send.ts). On the Internet's sheet, on Ready and on Home (#488).
//
// Under them is "Use a 4G modem" (#507): a home with no internet cable, whose every port is its own. A
// phone on the router's USB is one too; only the documentation says so.
import { useState } from 'react'
import { api, isUnreachable, type Wan } from '../api/client'
import { IN_PLACE, write } from '../api/write'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

/** What asks for the internet port, wherever the appliance knows none of its ports as that one. */
export const CHOOSE_PORT = 'Choose the port for the internet cable.'

/** Whether the appliance knows none of its ports as the internet's: none was found or chosen, or a restored file named one this box doesn't have. */
export const portUnknown = (wan: Wan) => !wan.status.checking && !wan.spec.mobile && !wan.status.ports.includes(wan.spec.port ?? -1)

/** The ports, named by the element with the id `labelledBy`. */
export function WanPorts({ wan, labelledBy }: { wan: Wan; labelledBy: string }) {
  const [refused, setRefused] = useState<{ port?: number; message: string } | null>(null)
  const { hint, pending, send } = useSend()
  /** A port, or the 4G modem in its place. */
  const choose = async (port?: number) => {
    setRefused(null)
    // The port outlined red says the appliance refused it; the client's words for a request that
    // didn't get through go over the screen, since it is not the port's fault.
    const { refusal } = await write(api.PATCH('/api/v1/wans/{id}', { params: { path: { id: wan.id } }, body: { spec: port === undefined ? { mobile: true } : { port } } }), IN_PLACE)
    if (refusal && !isUnreachable(refusal)) setRefused({ port, message: refusal.message })
  }
  return (
    <>
      <div role="radiogroup" aria-labelledby={labelledBy} className="grid grid-cols-4 gap-2">
        {wan.status.ports.map((port) => (
          <Port key={port} port={port} chosen={port === wan.spec.port} refused={port === refused?.port} why={hint} pending={pending === String(port)} onChoose={() => send(String(port), () => choose(port))} />
        ))}
        <Modem chosen={wan.spec.mobile} why={hint} pending={pending === MODEM} onChoose={() => send(MODEM, () => choose())} />
      </div>
      {refused && <p role="alert" className="mt-2 px-1 text-sm text-red-600">{refused.message}</p>}
    </>
  )
}

const MODEM = 'modem'

/** No port: a 4G modem on the router's USB. */
function Modem({ chosen, why, pending, onChoose }: { chosen: boolean; why: string | undefined; pending: boolean; onChoose: () => void }) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      {...blocked(why)}
      aria-busy={pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!why) onChoose()
      }}
      className={cx(
        'col-span-full flex min-h-12 items-center justify-center gap-2 rounded-xl bg-white text-sm font-semibold shadow-sm ring-2',
        chosen ? 'text-blue-700 ring-blue-600' : 'text-slate-600 ring-transparent',
        why && 'cursor-not-allowed opacity-40',
      )}
    >
      Use a 4G modem
      {pending && <Spinner />}
    </button>
  )
}

/** One port of the box, drawn as its socket with its number under it, as in the prototype. */
function Port({ port, chosen, refused, why, pending, onChoose }: {
  port: number
  chosen: boolean
  refused: boolean
  /** Why a tap does nothing now, if it doesn't. */
  why: string | undefined
  /** Its request is on its way. */
  pending: boolean
  onChoose: () => void
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      aria-label={`Port ${port}`}
      {...blocked(why)}
      aria-busy={pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!why) onChoose()
      }}
      className={cx(
        'flex flex-col items-center gap-1 rounded-xl bg-white py-2 shadow-sm ring-2',
        chosen ? 'ring-blue-600' : refused ? 'ring-red-500' : 'ring-transparent',
        why && 'cursor-not-allowed opacity-40',
      )}
    >
      <span className={cx('flex h-10 w-12 items-end justify-center rounded-md border-2 pb-1', chosen ? 'border-blue-600 bg-blue-50' : 'border-slate-300')} aria-hidden="true">
        <span className={cx('h-3 w-6 rounded-sm', chosen ? 'bg-blue-600' : 'bg-slate-700')} />
      </span>
      <span className={cx('text-sm font-semibold', chosen ? 'text-blue-700' : 'text-slate-600')}>{pending ? <Spinner /> : port}</span>
    </button>
  )
}
