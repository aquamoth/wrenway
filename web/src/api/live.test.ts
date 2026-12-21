import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LiveSocket } from './live'

/** A WebSocket the test plays the appliance's end of. */
class FakeSocket {
  static readonly OPEN = 1
  static all: FakeSocket[] = []
  readyState = 0
  closed = false
  sent: unknown[] = []
  onopen: (() => void) | null = null
  onmessage: ((event: { data: string }) => void) | null = null
  onclose: ((event: { code: number }) => void) | null = null
  constructor(readonly url: string) {
    FakeSocket.all.push(this)
  }
  send(data: string) {
    this.sent.push(JSON.parse(data))
  }
  close() {
    this.closed = true
  }
  /** The appliance accepts it. */
  open() {
    this.readyState = FakeSocket.OPEN
    this.onopen?.()
  }
  /** The appliance sends a message. */
  say(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) })
  }
  /** The appliance closes it, with `code`. */
  end(code: number) {
    this.readyState = 3
    this.onclose?.({ code })
  }
}

const SESSION_ENDED = 4001
const sockets = () => FakeSocket.all
const latest = () => FakeSocket.all[FakeSocket.all.length - 1]
const snapshot = { topic: 'devices', kind: 'snapshot', items: [{ id: '1' }] }

beforeEach(() => {
  FakeSocket.all = []
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** A page's live socket, with one subscriber to `devices` that has had its snapshot. */
function following() {
  const live = new LiveSocket(() => 'wss://router.example/api/v1/events')
  const heard = vi.fn()
  const stop = live.subscribe('devices', heard)
  latest().open()
  latest().say(snapshot)
  expect(live.get('devices')).toEqual(snapshot.items)
  return { live, heard, stop }
}

describe("the page's live socket", () => {
  it('reconnects by itself while someone follows a topic', () => {
    following()
    latest().end(1006)
    vi.advanceTimersByTime(250)
    expect(sockets()).toHaveLength(2)
  })

  it('forgets what it had once the session ended, and tells who follows it', () => {
    const { live, heard } = following()
    const signedOut = vi.fn()
    live.onSignedOut(signedOut)
    heard.mockClear()
    latest().end(SESSION_ENDED)
    expect(live.get('devices')).toBeUndefined()
    expect(heard).toHaveBeenCalled()
    expect(signedOut).toHaveBeenCalled()
  })

  it('opens no new socket once the session ended and nobody follows anything, as on the sign-in page', () => {
    const { live, stop } = following()
    live.onSignedOut(stop)
    latest().end(SESSION_ENDED)
    vi.advanceTimersByTime(60_000)
    expect(sockets()).toHaveLength(1)
  })

  it('closes, stops and forgets once nobody follows anything for a moment, and opens again for the next subscriber', () => {
    const { live, stop } = following()
    stop()
    vi.advanceTimersByTime(1000)
    expect(latest().closed).toBe(true)
    expect(live.isOpen).toBe(false)
    expect(live.get('devices')).toBeUndefined()
    vi.advanceTimersByTime(60_000)
    expect(sockets()).toHaveLength(1)

    live.subscribe('devices', () => {})
    expect(sockets()).toHaveLength(2)
  })

  it('stays open through a moment with nobody, as when React subscribes a component afresh', () => {
    const { live, stop } = following()
    stop()
    live.subscribe('devices', () => {})
    vi.advanceTimersByTime(2000)
    expect(latest().closed).toBe(false)
    expect(sockets()).toHaveLength(1)
    expect(live.get('devices')).toEqual(snapshot.items)
  })
})

describe('the live socket, once the page shows again or the browser has a network again', () => {
  /** The page's document and window, which say when it shows and when the browser is online. */
  function browser(visibilityState: string) {
    const document = Object.assign(new EventTarget(), { visibilityState })
    const window = new EventTarget()
    vi.stubGlobal('document', document)
    vi.stubGlobal('window', window)
    return { document, window }
  }

  /** Following `devices` on a socket that was lost, and an attempt to reach the appliance again that hangs. */
  function hanging() {
    const page = following()
    latest().end(1006)
    vi.advanceTimersByTime(250)
    expect(sockets()).toHaveLength(2)
    return page
  }

  it('gives up an attempt that hangs and tries again at once when the page shows again', () => {
    const { document } = browser('visible')
    hanging()
    document.dispatchEvent(new Event('visibilitychange'))
    expect(sockets()[1].closed).toBe(true)
    expect(sockets()).toHaveLength(3)
    latest().open()
    latest().say(snapshot)
    // The given-up attempt's late close changes nothing.
    sockets()[1].end(1006)
    vi.advanceTimersByTime(2000)
    expect(sockets()).toHaveLength(3)
  })

  it('tries again at once when the browser is online again', () => {
    const { window } = browser('visible')
    hanging()
    window.dispatchEvent(new Event('online'))
    expect(sockets()).toHaveLength(3)
  })

  it('leaves an open socket be when the page shows again', () => {
    const { document } = browser('visible')
    following()
    document.dispatchEvent(new Event('visibilitychange'))
    expect(sockets()).toHaveLength(1)
    expect(latest().closed).toBe(false)
  })

  it('waits while the page is hidden', () => {
    const { document } = browser('hidden')
    hanging()
    document.dispatchEvent(new Event('visibilitychange'))
    expect(sockets()).toHaveLength(2)
  })
})
