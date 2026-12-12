import dgram from 'node:dgram'
import net from 'node:net'

// A test's programs listen on ports the testbed picks for them, and several tests run at once. So a
// port is picked at random below the range the computer hands out to outgoing connections (from
// 32768 on Linux, from 49152 on Windows and macOS), where no connection's own port can take it
// between the pick and its program listening on it; and it is held, bound, until just before its
// program starts (`Held.release`), so a test picking meanwhile sees it taken and picks another.
const LOWEST = 20_000
const HIGHEST = 32_767

/** Ports picked and held, until `release` lets them go for the program that listens on them. */
export interface Held {
  ports: number[]
  /** Lets the ports go. Again, it does nothing. */
  release: () => Promise<void>
}

function portRange(): [number, number] {
  // Partition the range across Playwright workers so two workers in the same run never pick a port
  // another worker just released for its child process. Outside Playwright, use the whole range.
  const index = Number(process.env.TEST_PARALLEL_INDEX)
  if (!Number.isInteger(index) || index < 0) return [LOWEST, HIGHEST]
  const slices = 16
  const size = Math.floor((HIGHEST - LOWEST + 1) / slices)
  const start = LOWEST + (index % slices) * size
  return [start, start + size - 1]
}

function randomPort(): number {
  const [low, high] = portRange()
  return low + Math.floor(Math.random() * (high - low + 1))
}

/** Binds a TCP server on a random port of the range on 127.0.0.1, another until one is free. */
async function holdTcp(): Promise<{ server: net.Server; sockets: Set<net.Socket> }> {
  for (;;) {
    const sockets = new Set<net.Socket>()
    const server = net.createServer((socket) => {
      sockets.add(socket)
      socket.once('close', () => sockets.delete(socket))
    })
    const bound = await new Promise<boolean>((resolve) => {
      server.once('error', () => resolve(false))
      server.listen(randomPort(), '127.0.0.1', () => resolve(true))
    })
    if (bound) return { server, sockets }
  }
}

/** Binds a UDP socket on a random port of the range on 127.0.0.1, another until one is free. */
async function holdUdp(): Promise<dgram.Socket> {
  for (;;) {
    const socket = dgram.createSocket('udp4')
    const bound = await new Promise<boolean>((resolve) => {
      socket.once('error', () => resolve(false))
      socket.bind(randomPort(), '127.0.0.1', () => resolve(true))
    })
    if (bound) return socket
  }
}

/** `count` TCP ports that nothing listens on, each another, held until `release`. */
export async function holdPorts(count: number): Promise<Held> {
  const held = await Promise.all(Array.from({ length: count }, holdTcp))
  let released: Promise<void> | undefined
  return {
    ports: held.map(({ server }) => (server.address() as net.AddressInfo).port),
    release: () =>
      (released ??= Promise.all(
        held.map(
          ({ server, sockets }) =>
            new Promise((resolve) => {
              server.close(resolve)
              for (const socket of sockets) socket.destroy()
            }),
        ),
      ).then(() => undefined)),
  }
}

/** A UDP port that nothing has bound on 127.0.0.1, held until `release`. */
export async function holdUdpPort(): Promise<Held> {
  const socket = await holdUdp()
  let released: Promise<void> | undefined
  return {
    ports: [socket.address().port],
    release: () => (released ??= new Promise((resolve) => socket.close(() => resolve()))),
  }
}

/** A TCP port that nothing listens on right now, for a program started at once. */
export async function freePort(): Promise<number> {
  const held = await holdPorts(1)
  await held.release()
  return held.ports[0]
}

/** Waits until `check` passes, or throws after `ms`. */
export async function until(what: string, check: () => Promise<boolean>, ms = 15_000): Promise<void> {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await check().catch(() => false)) return
    await new Promise((r) => setTimeout(r, 25))
  }
  throw new Error(`timed out after ${ms} ms waiting for ${what}`)
}

/** Resolves whether something accepts a TCP connection on `port` of 127.0.0.1 right now. */
export function canConnect(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = net.connect(port, '127.0.0.1')
    socket.once('connect', () => {
      socket.destroy()
      resolve(true)
    })
    socket.once('error', () => resolve(false))
  })
}
