// The one live-subscription hook: `useLive(topic)` gives a topic's items, kept current over the
// WebSocket at /api/v1/events. The server sends a topic's whole state first (`snapshot`), then
// each item as it is after every change (`changed`); every topic follows that shape, so this one
// hook serves them all. The browser only caches: the core owns every value.
//
// One socket is shared by the whole page. It opens with the first subscriber, subscribes to every
// topic in use, and reconnects by itself, getting each topic's state again when it does.
import { useSyncExternalStore } from 'react'
import type { Schemas } from './client'

export type Topic = Schemas['Topic']
type Message = Schemas['ServerMessage']
type ItemOf<T extends Topic> = Extract<Message, { topic: T; kind: 'snapshot' }>['items'][number]
type Item = { id: string }

class LiveSocket {
  private socket: WebSocket | null = null
  private retry: ReturnType<typeof setTimeout> | null = null
  private failures = 0
  /** Each topic's items, in the server's order; `undefined` until its first snapshot. */
  private items = new Map<Topic, Item[]>()
  private listeners = new Map<Topic, Set<() => void>>()

  subscribe(topic: Topic, listener: () => void): () => void {
    const set = this.listeners.get(topic) ?? new Set()
    const first = set.size === 0
    set.add(listener)
    this.listeners.set(topic, set)
    if (!this.socket && !this.retry) this.connect()
    else if (first) this.send(topic)
    return () => {
      set.delete(listener)
      if (set.size === 0) this.listeners.delete(topic)
    }
  }

  get(topic: Topic): Item[] | undefined {
    return this.items.get(topic)
  }

  private connect() {
    this.retry = null
    const url = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/v1/events`
    const socket = new WebSocket(url)
    this.socket = socket
    socket.onopen = () => {
      this.failures = 0
      for (const topic of this.listeners.keys()) this.send(topic)
    }
    socket.onmessage = (event) => this.receive(JSON.parse(event.data) as Message)
    socket.onclose = () => {
      this.socket = null
      // Try again soon, then less often: 0.25 s, 0.5 s, 1 s, 2 s, 2 s, …
      const delay = Math.min(2000, 250 * 2 ** this.failures++)
      this.retry = setTimeout(() => this.connect(), delay)
    }
  }

  private send(topic: Topic) {
    if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(JSON.stringify({ type: 'subscribe', topic }))
  }

  private receive(message: Message) {
    const { topic } = message
    if (message.kind === 'snapshot') {
      this.items.set(topic, message.items)
    } else {
      const current = this.items.get(topic) ?? []
      const at = current.findIndex((i) => i.id === message.item.id)
      this.items.set(topic, at < 0 ? [...current, message.item] : current.map((i, n) => (n === at ? message.item : i)))
    }
    for (const listener of this.listeners.get(topic) ?? []) listener()
  }
}

const live = new LiveSocket()

/** A topic's items, live. `undefined` until the server has sent them the first time. */
export function useLive<T extends Topic>(topic: T): ItemOf<T>[] | undefined {
  return useSyncExternalStore(
    (listener) => live.subscribe(topic, listener),
    () => live.get(topic) as ItemOf<T>[] | undefined,
  )
}
