// The one live-subscription hook: `useLive(topic)` gives a topic's items, kept current over the
// WebSocket at /api/v1/events. The server sends a topic's whole state first (`snapshot`), then
// each item as it is after every change (`changed`); every topic follows that shape, so this one
// hook serves them all. The browser only caches: the core owns every value.
//
// One socket is shared by the whole page. It opens with the first subscriber, subscribes to every
// topic in use, and reconnects by itself, getting each topic's state again when it does.
// `probe(topic)` opens a connection of its own beside it: a new connection that gets through proves
// this browser still reaches the appliance, as the confirm window asks after a risky change.
// `onSignedOut(listener)` hears when the appliance closes the socket because its session ended, as
// at a takeover of setup (close code `SESSION_ENDED`). `useReachable()` says whether the socket is
// open now: whether this page reaches the appliance.
import { useCallback, useSyncExternalStore } from 'react'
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
  /** Who hears that this browser's session ended. */
  private signedOut = new Set<() => void>()
  /** Whether the socket is open now, and who hears when that changes. */
  private opened = false
  private openListeners = new Set<() => void>()

  onOpenChanged(listener: () => void): () => void {
    this.openListeners.add(listener)
    return () => void this.openListeners.delete(listener)
  }

  get isOpen(): boolean {
    return this.opened
  }

  private setOpen(open: boolean) {
    this.opened = open
    for (const listener of this.openListeners) listener()
  }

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

  private connect() {
    this.retry = null
    const socket = new WebSocket(eventsUrl())
    this.socket = socket
    socket.onopen = () => {
      this.failures = 0
      this.setOpen(true)
      for (const topic of this.listeners.keys()) this.send(topic)
    }
    socket.onmessage = (event) => this.receive(JSON.parse(event.data) as Message)
    socket.onclose = (event) => {
      this.socket = null
      this.setOpen(false)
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
    } else {
      const current = this.items.get(topic) ?? []
      const at = current.findIndex((i) => idOf(i) === idOf(message.item))
      this.items.set(topic, at < 0 ? [...current, message.item] : current.map((i, n) => (n === at ? message.item : i)))
    }
    for (const listener of this.listeners.get(topic) ?? []) listener()
  }
}

const live = new LiveSocket()

function eventsUrl() {
  return `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/v1/events`
}

/** How long a probe waits to get through before it counts as cut off. */
const PROBE_WITHIN = 5000

/** A topic's items, live. `undefined` until the server has sent them the first time. */
export function useLive<T extends Topic>(topic: T): ItemOf<T>[] | undefined {
  // The same subscribe function on every render, so React keeps the subscription. A new one each time
  // makes React unsubscribe and subscribe again on every render; with every component that follows a
  // topic rendering at once, the topic then has nobody for a moment, is subscribed afresh, and its
  // snapshot renders them all again, without end.
  const subscribe = useCallback((listener: () => void) => live.subscribe(topic, listener), [topic])
  return useSyncExternalStore(subscribe, () => live.get(topic) as ItemOf<T>[] | undefined)
}

/**
 * Whether this page reaches the appliance now: its live socket is open. False before it first opens,
 * and while it reconnects. Only a page that follows some topic (`useLive`) has a socket.
 */
export function useReachable(): boolean {
  return useSyncExternalStore(subscribeOpen, () => live.isOpen)
}

const subscribeOpen = (listener: () => void) => live.onOpenChanged(listener)

/**
 * Opens a connection of its own to the appliance, beside the page's live socket, and gives the first
 * snapshot of `topic` it receives, then closes it; `null` when it can't get through. A new connection
 * that gets through proves this browser reaches the appliance as it is now: one opened before a
 * change may outlast it even where the change refuses new ones.
 */
export function probe<T extends Topic>(topic: T): Promise<ItemOf<T>[] | null> {
  return new Promise((resolve) => {
    const socket = new WebSocket(eventsUrl())
    const finish = (items: ItemOf<T>[] | null) => {
      clearTimeout(timeout)
      socket.onopen = socket.onmessage = socket.onclose = null
      socket.close()
      resolve(items)
    }
    const timeout = setTimeout(() => finish(null), PROBE_WITHIN)
    socket.onopen = () => socket.send(JSON.stringify({ type: 'subscribe', topic }))
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data) as Message
      if (message.topic === topic && message.kind === 'snapshot') finish(message.items as ItemOf<T>[])
    }
    socket.onclose = () => finish(null)
  })
}

/** Calls `listener` whenever the appliance says this browser's session ended. Gives the call that stops it. */
export function onSignedOut(listener: () => void): () => void {
  return live.onSignedOut(listener)
}
