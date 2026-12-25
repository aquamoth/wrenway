// The door an access group's code opens (#451): while the page shows the code, a device nobody has seen
// before that joins the Wi-Fi goes straight into the group. The page opens it as it shows the code,
// and closes it as it stops, also when the page itself goes; the appliance closes it after a while
// anyway. The code itself is the household's ordinary one, so with the door closed it is only that.
import { useEffect, useState } from 'react'
import { api, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { SILENT, write } from '../api/write'

type OpenDoor = Schemas['OpenDoor']

export type Door = {
  /** Being opened, open, or closed: by time, by another page that opened one, or by the router. */
  state: 'opening' | 'open' | 'closed'
  /** Seconds left until it closes by itself, while it is open. */
  left: number
  /** The devices it let in since the page first opened it, by id, oldest first. */
  letIn: string[]
  /** Opens it again, once it is closed. */
  again: () => void
}

/** Keeps the door open to the access group `group` while `wanted`. */
export function useDoor(group: string, wanted: boolean): Door {
  const live = useLive('open_door')
  // The door this page opened last, with when it closes by the page's own clock; `null` once it is
  // closed, and `undefined` until the appliance has answered.
  const [mine, setMine] = useState<{ id: string; closes: number } | null>()
  // Whether the live topic has told of it: what it says before it does is older than the answer.
  const [told, setTold] = useState(false)
  const [turn, setTurn] = useState(0)
  const [letIn, setLetIn] = useState<string[]>([])
  const [now, setNow] = useState(Date.now)

  useEffect(() => {
    if (!wanted) return
    let id: string | undefined
    let gone = false
    const close = () => {
      // Kept alive, so it still goes out as the page closes.
      if (id) void write(api.DELETE('/api/v1/open-door/{id}', { params: { path: { id } }, keepalive: true }), SILENT)
      id = undefined
    }
    const open = async () => {
      const { data } = await write(api.POST('/api/v1/open-door', { body: { spec: { group } } }))
      id = data?.id
      if (gone) return close()
      setNow(Date.now())
      setMine(data ? { id: data.id, closes: Date.now() + data.status.seconds_left * 1000 } : null)
    }
    void open()
    window.addEventListener('pagehide', close)
    return () => {
      gone = true
      window.removeEventListener('pagehide', close)
      close()
    }
  }, [group, wanted, turn])

  const id = mine?.id
  const heard: OpenDoor | undefined = live?.find((door) => door.id === id)
  if (heard && !told) setTold(true)
  if (told && !heard && mine) setMine(null)
  const arrived = heard?.status.let_in.filter((device) => !letIn.includes(device))
  if (arrived?.length) setLetIn([...letIn, ...arrived])

  const left = mine ? Math.max(0, Math.ceil((mine.closes - now) / 1000)) : 0
  const open = left > 0
  useEffect(() => {
    if (!open) return
    const tick = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(tick)
  }, [open])

  return {
    state: mine === undefined ? 'opening' : open ? 'open' : 'closed',
    left,
    letIn,
    again: () => {
      setMine(undefined)
      setTold(false)
      setTurn(turn + 1)
    },
  }
}

/** Whether a new device can be put straight into this access group: not into the one it lands in by itself, nor the Black hole. */
export const takesNewDevices = (group: string) => group !== 'untrusted' && group !== 'black_hole'

/** Seconds as a countdown reads: `4:07`. */
export const countdown = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
