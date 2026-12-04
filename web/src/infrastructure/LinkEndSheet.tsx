// Change a link (#149): the sheet a link's Change opens over the item's sheet. One end stays (this
// item's port), and the owner picks the other end: the router or a switch or an access point the
// router knows, and its port. Each item is a heading and its ports, drawn as on the WAN sheet; one
// whose ports the router can't tell (it doesn't answer over SNMP) is one choice of its own. The
// other end the link has now is the choice outlined blue.
//
// A tap sets the link by hand at once (POST /links), as every edit in a sheet does: it wins over
// what the router works out, takes the place of whatever was on that port, and stays whatever a new
// reading says. The sheet stays open, following the link live, so the new choice is the one outlined
// blue; dismissing it shows the item's sheet again. A choice the appliance refused is outlined red,
// with its words in the notification bar. While the page can't reach the router every choice is
// grayed out (ui/send.ts), and a tapped one shows a spinner until the appliance has answered.
import { useState } from 'react'
import { api, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import type { SheetProps } from '../ui/sheets'
import { Spinner } from '../ui/Spinner'

type ItemPort = Schemas['ItemPort']

/** The end of a link that stays, and which end it is: the one nearer the router, or the farther. */
export type Stays = { end: ItemPort; as: 'near' | 'far' }

const same = (a: ItemPort, b: ItemPort) => a.item === b.item && (a.port ?? null) === (b.port ?? null)
const key = (end: ItemPort) => `${end.item}:${end.port ?? ''}`

/** Whether an item can be the other end of a link set by hand: the router, or a switch or an access point it knows. */
function linkable(item: Infrastructure): boolean {
  const { kind, trusted, group } = item.spec
  if (kind === 'appliance') return true
  return (kind === 'switch' || kind === 'access_point') && !!trusted && group !== 'black_hole'
}

export function LinkEndSheet({ stays, open, onClose }: SheetProps & { stays: Stays }) {
  const infrastructure = useLive('infrastructure') ?? []
  const links = useLive('links') ?? []
  const { hint, pending, send } = useSend()
  const [refused, setRefused] = useState<string | null>(null)
  const here = infrastructure.find((i) => i.id === stays.end.item)
  const link = links.find((l) => same(l.status.ends[stays.as === 'near' ? 0 : 1], stays.end))
  const now = link?.status.ends[stays.as === 'near' ? 1 : 0]
  const title = here ? (stays.end.port ? `${here.spec.name}, port ${stays.end.port}` : here.spec.name) : ''

  const choose = async (other: ItemPort) => {
    setRefused(null)
    const ends = stays.as === 'near' ? [stays.end, other] : [other, stays.end]
    const { refusal } = await write(api.POST('/api/v1/links', { body: { spec: { ends } } }))
    if (refusal) setRefused(key(other))
  }
  const choice = (other: ItemPort) => ({
    chosen: !!now && same(now, other),
    refused: refused === key(other),
    pending: pending === key(other),
    why: hint,
    onChoose: () => send(key(other), () => choose(other)),
  })

  return (
    <BottomSheet open={open} onClose={onClose} label="Change link">
      <h2 className="text-xl font-bold">Change link</h2>
      <p className="mt-1 text-sm text-slate-500">From {title} to:</p>
      {infrastructure
        .filter((item) => linkable(item) && item.id !== stays.end.item)
        .map((item) => {
          const ports = item.status.ports.filter((p) => !p.wan)
          return (
            <section key={item.id} aria-label={item.spec.name} className="mt-5">
              {ports.length ? (
                <>
                  <h3 className="mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase">{item.spec.name}</h3>
                  <div role="radiogroup" aria-label={item.spec.name} className="grid grid-cols-4 gap-2">
                    {ports.map(({ port }) => (
                      <Choice key={port} label={`Port ${port}`} text={String(port)} {...choice({ item: item.id, port })} />
                    ))}
                  </div>
                </>
              ) : (
                <div role="radiogroup" aria-label={item.spec.name}>
                  <Choice label={item.spec.name} text={item.spec.name} wide {...choice({ item: item.id, port: null })} />
                </div>
              )}
            </section>
          )
        })}
    </BottomSheet>
  )
}

/** One choice of the other end: a port (its number), or an item whose ports aren't known (its name). */
function Choice({ label, text, wide, chosen, refused, pending, why, onChoose }: {
  label: string
  text: string
  wide?: boolean
  chosen: boolean
  refused: boolean
  pending: boolean
  /** Why a tap does nothing now, if it doesn't. */
  why: string | undefined
  onChoose: () => void
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      aria-label={label}
      {...blocked(why)}
      aria-busy={pending || undefined}
      onClick={(e) => {
        e.currentTarget.blur()
        if (!why && !chosen) onChoose()
      }}
      className={cx(
        'flex min-h-12 items-center justify-center gap-2 rounded-xl bg-white px-3 font-semibold shadow-sm ring-2',
        wide && 'w-full justify-start',
        chosen ? 'text-blue-700 ring-blue-600' : refused ? 'text-slate-700 ring-red-500' : 'text-slate-700 ring-transparent',
        why && 'cursor-not-allowed opacity-40',
      )}
    >
      {pending ? <Spinner className="text-blue-600" /> : text}
    </button>
  )
}
