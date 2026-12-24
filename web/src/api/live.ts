// The one live-subscription hook: `useLive(topic)` gives a topic's items, kept current over the
// WebSocket at /api/v1/events. The server sends a topic's whole state first (`snapshot`), then
// each item as it is after every change (`changed`); every topic follows that shape, so this one
// hook serves them all. The browser only caches: the core owns every value.
//
// One socket is shared by the whole page. It opens with the first subscriber, subscribes to every
// topic in use, and reconnects by itself, getting each topic's state again when it does. Once nobody
// has followed any topic for a moment (`IDLE_AFTER`), as on the sign-in page, which follows nothing,
// it closes, stops reconnecting, and forgets what it had: the next subscriber opens it again.
// `probe(topic)` opens a connection of its own beside it: a new connection that gets through proves
// this browser still reaches the appliance, as the confirm window asks after a risky change.
// `onSignedOut(listener)` hears when the appliance closes the socket because its session ended, as
// at a takeover of setup (close code `SESSION_ENDED`); what the socket had is that session's, so it
// is forgotten at once. `useReachable()` says whether the socket is open now: whether this page
// reaches the appliance.
//
// The appliance sends a heartbeat on the socket every 2 seconds, so the socket is never silent while
// the link works. A link that dies without closing it, as when a cable is pulled, goes silent: after
// 5 seconds without a word (`SILENT_FOR`) the page gives that socket up, counts the appliance lost
// since it last heard it (`lostSince()`), and opens a new one. While it isn't open, a page that
// shows again, or a browser that has a network again, tries again at once: the phone may have joined
// another Wi-Fi.
//
// `onLive(topic, heard)` calls `heard` for every message on a topic, for what adds them up (#386).
//
// Each heartbeat also says what the core's clock reads: the page keeps the difference to its own, so
// it can give each write a deadline in the core's time (`coreClock()`, api/client.ts).
import { useCallback, useSyncExternalStore } from 'react'
import type { Schemas } from './client'

export type Topic = Schemas['Topic']
type Message = Schemas['ServerMessage']
type ItemOf<T extends Topic> = Extract<Message, { topic: T; kind: 'snapshot' }>['items'][number]
// An item of a topic. Every topic's items have an `id`, but for those of `setup`, `revert_notice`, `floor_plans` and
// `traffic`, one at most, which have none and are only ever sent whole, in a `snapshot`.
type Item = object
const idOf = (item: Item) => (item as { id?: string }).id

/**
 * The close code of a socket whose session ended while it was open (`SESSION_ENDED` in
 * crates/core/src/api/events.rs). A socket opened before the admin password existed, which never had
 * a session, is closed with 1008 instead, and simply reconnects, with the cookie if there is one now.
 */
const SESSION_ENDED = 4001

/**
 * How long the page may hear nothing on its socket before it takes the appliance for lost, in
 * milliseconds. The appliance sends a heartbeat every 2 seconds (`HEARTBEAT` in
 * crates/core/src/api/events.rs), so this is two missed in a row, and some. A link that dies without
 * closing the socket, as when a cable is pulled, goes silent: the page gives that socket up and opens
 * a new one. A new socket that hasn't opened by then is given up too, and tried again.
 */
const SILENT_FOR = 5000

/**
 * How long the socket stays once nobody follows any topic, in milliseconds. React drops a component's
 * subscription and makes the next one's in the same moment, as when a tab changes: that is no reason
 * to close it.
 */
const IDLE_AFTER = 1000

export class LiveSocket {
  private socket: WebSocket | null = null
  private retry: ReturnType<typeof setTimeout> | null = null
  private watchdog: ReturnType<typeof setTimeout> | null = null
  private idle: ReturnType<typeof setTimeout> | null = null
  private failures = 0
  /** When the page last heard the appliance on its socket, or started a new one. */
  private heard = 0
  /**
   * The core's clock less the page's, as the open socket's latest heartbeat said it; `undefined`
   * until a socket has said it, and again once it is gone: a core that started again has a clock of
   * its own.
   */
  private offset: number | undefined
  /** Each topic's items, in the server's order; `undefined` until its first snapshot. */
  private items = new Map<Topic, Item[]>()
  private listeners = new Map<Topic, Set<() => void>>()
  /** Who hears that this browser's session ended. */
  private signedOut = new Set<() => void>()
  /** Whether the socket is open now, since when it is not, and who hears when that changes. */
  private opened = false
  private lost = Date.now()
  private openListeners = new Set<() => void>()

  constructor(private readonly url: () => string = eventsUrl) {
    // A page that was hidden may have been frozen, and heard nothing meanwhile: the socket gets a
    // fresh while to prove itself once it shows again. One that isn't open tries again at once, as
    // when the browser has a network again: the phone may be on another Wi-Fi now (`tryNow`).
    if (typeof document !== 'undefined')
      document.addEventListener('visibilitychange', () => {
        this.heard = Date.now()
        if (document.visibilityState === 'visible') this.tryNow()
      })
    if (typeof window !== 'undefined') window.addEventListener('online', () => this.tryNow())
    // Where the browser says so (Chrome), another network, as another Wi-Fi.
    if (typeof navigator !== 'undefined') (navigator as { connection?: EventTarget }).connection?.addEventListener('change', () => this.tryNow())
  }

  onOpenChanged(listener: () => void): () => void {
    this.openListeners.add(listener)
    return () => void this.openListeners.delete(listener)
  }

  get isOpen(): boolean {
    return this.opened
  }

  /** What the core's clock reads now, as far as the page can tell; `undefined` while it can't. */
  get coreClock(): number | undefined {
    return this.offset === undefined ? undefined : Date.now() + this.offset
  }

  /** When the page last heard the appliance on a socket that was open, before it lost it. */
  get lostSince(): number {
    return this.lost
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
      if (this.listeners.size === 0 && !this.idle) this.idle = setTimeout(() => this.stopIfIdle(), IDLE_AFTER)
    }
  }

  /** Once nobody follows any topic still: closes the socket, stops reconnecting, and forgets every topic's items. */
  private stopIfIdle() {
    this.idle = null
    if (this.listeners.size > 0) return
    if (this.retry) clearTimeout(this.retry)
    this.retry = null
    const socket = this.socket
    if (socket) {
      this.forget(socket)
      socket.close()
      if (this.opened) {
        this.lost = Date.now()
        this.setOpen(false)
      }
    }
    this.items.clear()
    this.failures = 0
  }

  /** Stops listening to `socket`, which is gone or going. */
  private forget(socket: WebSocket) {
    socket.onopen = socket.onmessage = socket.onclose = null
    if (this.watchdog) clearTimeout(this.watchdog)
    this.watchdog = null
    this.offset = undefined
    this.socket = null
  }

  get(topic: Topic): Item[] | undefined {
    return this.items.get(topic)
  }

  private connect() {
    this.retry = null
    // Nobody follows anything any more, as after a sign-out: no socket until someone does.
    if (this.listeners.size === 0) return
    const socket = new WebSocket(this.url())
    this.socket = socket
    this.heard = Date.now()
    this.watch(socket)
    socket.onopen = () => {
      this.heard = Date.now()
      this.failures = 0
      this.setOpen(true)
      for (const topic of this.listeners.keys()) this.send(topic)
    }
    socket.onmessage = (event) => {
      this.heard = Date.now()
      this.receive(JSON.parse(event.data) as Message)
    }
    socket.onclose = (event) => this.closed(socket, Date.now(), event.code)
  }

  /**
   * While the socket isn't open: gives up the attempt under way, which may hang on a network the
   * device has left (as when a phone has joined another Wi-Fi meanwhile), and tries again now, rather
   * than once that attempt has been silent for `SILENT_FOR` and the next try is due.
   */
  private tryNow() {
    if (this.opened || this.listeners.size === 0) return
    if (this.retry) clearTimeout(this.retry)
    const socket = this.socket
    if (socket) {
      this.forget(socket)
      socket.close()
    }
    this.failures = 0
    this.connect()
  }

  /** Gives `socket` up once it has been silent for `SILENT_FOR`, opening or open. */
  private watch(socket: WebSocket) {
    const quiet = Date.now() - this.heard
    if (quiet < SILENT_FOR) {
      this.watchdog = setTimeout(() => this.watch(socket), SILENT_FOR - quiet)
      return
    }
    // Its close may never get through either: the page stops listening to it, and goes on.
    const heard = this.heard
    socket.close()
    this.closed(socket, heard)
  }

  /** `socket` is gone; the page last heard the appliance on it at `heard`. Opens another soon. */
  private closed(socket: WebSocket, heard: number, code?: number) {
    this.forget(socket)
    if (this.opened) {
      this.lost = heard
      this.setOpen(false)
    }
    if (code === SESSION_ENDED) {
      // What it had is the ended session's: nobody may read it any more.
      const topics = [...this.items.keys()]
      this.items.clear()
      for (const topic of topics) for (const listener of this.listeners.get(topic) ?? []) listener()
      for (const listener of this.signedOut) listener()
    }
    // Try again soon, then less often: 0.25 s, 0.5 s, 1 s, 2 s, 2 s, …
    const delay = Math.min(2000, 250 * 2 ** this.failures++)
    this.retry = setTimeout(() => this.connect(), delay)
  }

  private send(topic: Topic) {
    if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(JSON.stringify({ type: 'subscribe', topic }))
  }

  private receive(message: Message) {
    // A heartbeat says the appliance is there, which hearing it already told, and what its clock reads.
    if (message.topic === 'heartbeat') {
      this.offset = message.now - Date.now()
      return
    }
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
 * Calls `heard` with a topic's items for every message on it, one by one: for what adds up from each
 * reading, such as a live chart, where React's state would skip some. It isn't called with what the
 * page already has. Gives the call that stops it.
 */
export function onLive<T extends Topic>(topic: T, heard: (items: ItemOf<T>[]) => void): () => void {
  return live.subscribe(topic, () => {
    const items = live.get(topic) as ItemOf<T>[] | undefined
    if (items) heard(items)
  })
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
 * When the page last heard the appliance on its live socket, before it last lost it: when the socket
 * closed, or, for a link that went silent, its last heartbeat. A page that missed the appliance for a
 * while before it noticed says so at once.
 */
export function lostSince(): number {
  return live.lostSince
}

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
      if (message.topic === topic && 'kind' in message && message.kind === 'snapshot') finish(message.items as ItemOf<T>[])
    }
    socket.onclose = () => finish(null)
  })
}

/** Calls `listener` whenever the appliance says this browser's session ended. Gives the call that stops it. */
export function onSignedOut(listener: () => void): () => void {
  return live.onSignedOut(listener)
}

/**
 * What the core's clock reads now, in milliseconds, as its latest heartbeat on the page's live socket
 * said it, moved on by the page's own clock since: `undefined` while the page has no socket that said
 * it. The two clocks never have to agree: only the difference between them counts, and it is taken
 * afresh every two seconds. A heartbeat that took a while to arrive makes it read a little early.
 */
export function coreClock(): number | undefined {
  return live.coreClock
}
