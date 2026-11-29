// The one live-subscription hook: `useLive(topic)` gives a topic's items, kept current over the
// WebSocket at /api/v1/events. The server sends a topic's whole state first (`snapshot`), then
// each item as it is after every change (`changed`); every topic follows that shape, so this one
// hook serves them all. The browser only caches: the core owns every value.
//
// One socket is shared by the whole page. It opens with the first subscriber, subscribes to every
// topic in use, and reconnects by itself, getting each topic's state again when it does.
// `reconnected(topic)` makes it reconnect on purpose: after a risky change, a new connection that
// gets through proves this browser still reaches the appliance under the new state.
// `onSignedOut(listener)` hears when the appliance closes the socket because its session ended, as
// at a takeover of setup (close code `SESSION_ENDED`).
import { useSyncExternalStore } from 'react'
import type { Schemas } from './client'

export type Topic = Schemas['Topic']
type Message = Schemas['ServerMessage']
type ItemOf<T extends Topic> = Extract<Message, { topic: T; kind: 'snapshot' }>['items'][number]
// An item of a topic. Every topic's items have an `id`, but for `setup`'s one, which has none and is
// only ever sent whole, in a `snapshot`.
type Item = object
const idOf = (item: Item) => (item as { id?: string }).id

/**
 * The close code of a socket whose session ended while it was open (`SESSION_ENDED` in
 * crates/core/src/api/events.rs). A socket opened before the admin password existed, which never had
 * a session, is closed with 1008 instead, and simply reconnects, with the cookie if there is one now.
 */
const SESSION_ENDED = 4001

class LiveSocket {
  private socket: WebSocket | null = null
  private retry: ReturnType<typeof setTimeout> | null = null
  private failures = 0
  /** Each topic's items, in the server's order; `undefined` until its first snapshot. */
  private items = new Map<Topic, Item[]>()
  private listeners = new Map<Topic, Set<() => void>>()
  /** Who waits for a topic's next snapshot. */
  private waiting: { topic: Topic; resolve: (items: Item[]) => void }[] = []
  /** Who hears that this browser's session ended. */
  private signedOut = new Set<() => void>()

  onSignedOut(listener: () => void): () => void {
    this.signedOut.add(listener)
    return () => void this.signedOut.delete(listener)
  }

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

  /** Closes the socket and opens a new one, and gives the first snapshot of `topic` the new one gets. */
  reconnected(topic: Topic): Promise<Item[]> {
    return new Promise((resolve) => {
      // Subscribed while it waits, so the new socket asks for the topic.
      const stop = this.subscribe(topic, () => {})
      this.waiting.push({ topic, resolve: (items) => (stop(), resolve(items)) })
      if (this.retry) clearTimeout(this.retry)
      const old = this.socket
      if (old) {
        // Nothing more from the old socket counts, and its closing starts no retry.
        old.onmessage = old.onclose = null
        old.close()
      }
      this.connect()
    })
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
    socket.onclose = (event) => {
      this.socket = null
      if (event.code === SESSION_ENDED) for (const listener of this.signedOut) listener()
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
      const waiting = this.waiting.filter((w) => w.topic === topic)
      this.waiting = this.waiting.filter((w) => w.topic !== topic)
      for (const w of waiting) w.resolve(message.items)
    } else {
      const current = this.items.get(topic) ?? []
      const at = current.findIndex((i) => idOf(i) === idOf(message.item))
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

/**
 * Closes the live socket and opens a new one, and gives the first snapshot of `topic` the new one
 * receives: once it arrives, this browser has reached the appliance again over a new connection.
 */
export function reconnected<T extends Topic>(topic: T): Promise<ItemOf<T>[]> {
  return live.reconnected(topic) as Promise<ItemOf<T>[]>
}

/** Calls `listener` whenever the appliance says this browser's session ended. Gives the call that stops it. */
export function onSignedOut(listener: () => void): () => void {
  return live.onSignedOut(listener)
}
