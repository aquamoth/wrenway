// The testbed: what a test drives. Here it is backed by the hardware simulator: each test gets a
// fresh simulator and a fresh core (its own store, its own certificate, its own ports), and drives
// the simulator through its command line, as a person or an agent would. The core serves the
// built web UI over HTTPS, as an image will. Logs, the store and the certificate stay in the
// test's output directory.
import { execFile, spawn, type ChildProcess } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import https from 'node:https'
import os from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import { chromium, devices, test as base, type Browser, type Page } from '@playwright/test'
import { freePort, until } from './ports'

export const repo = path.resolve(import.meta.dirname, '../..')
const bin = path.join(process.env.CARGO_TARGET_DIR ?? path.join(repo, 'target'), 'debug')
const run = promisify(execFile)

export class Testbed {
  /** Sockets live in a short temporary directory: a socket path must be under 108 bytes. */
  private readonly sockets = fs.mkdtempSync(path.join(os.tmpdir(), 'wrenway-e2e-'))
  readonly halSocket = path.join(this.sockets, 'hal.sock')
  readonly controlSocket = path.join(this.sockets, 'simulator.sock')
  private simulator?: ChildProcess
  private core?: ChildProcess
  private coreStarts = 0
  private browser?: Browser

  /** The core's ports, picked free once, so a restarted core is at the same address. */
  private constructor(
    private readonly out: string,
    readonly httpsPort: number,
    readonly httpPort: number,
  ) {}

  static async create(out: string) {
    fs.mkdirSync(out, { recursive: true })
    return new Testbed(out, await freePort(), await freePort())
  }

  /** The web UI and the REST API over HTTPS, at the appliance's own name. */
  get url() {
    return `https://router.local:${this.httpsPort}`
  }

  /** The core's store; it keeps its certificate next to it. */
  get db() {
    return path.join(this.out, 'store.sqlite')
  }

  /** A simulator, then a core connected to it. */
  async start() {
    await this.startSimulator()
    await this.startCore()
  }

  /** The simulator, with `wrenway-sim run` options. Resolves once its control socket is there. */
  async startSimulator(options: string[] = []) {
    this.simulator = this.spawn('wrenway-sim', ['--socket', this.halSocket, '--control', this.controlSocket, 'run', ...options], 'simulator.log')
    await until('the simulator', async () => fs.existsSync(this.controlSocket))
  }

  /** Starts the core on the store of this test. Resolves once its API answers over HTTPS. */
  async startCore() {
    this.core = this.spawnCore()
    await until('the core to answer', async () => (await this.get('/api/v1/devices')).status === 200)
  }

  /** Starts the core and resolves with its exit code, for a core that is expected to stop. */
  async coreExitCode(): Promise<number | null> {
    const core = this.spawnCore()
    return new Promise((resolve) => core.once('exit', (code) => resolve(code)))
  }

  async stopCore() {
    const core = this.core
    this.core = undefined
    if (!core || core.exitCode !== null) return
    const exited = new Promise((resolve) => core.once('exit', resolve))
    core.kill('SIGTERM')
    await exited
  }

  async restartCore() {
    await this.stopCore()
    await this.startCore()
  }

  /** Runs a simulator subcommand, as `wrenway-sim <args>`, and gives its output. Throws when it fails. */
  async sim(...args: string[]): Promise<string> {
    const { stdout } = await run(path.join(bin, 'wrenway-sim'), ['--control', this.controlSocket, ...args])
    return stdout
  }

  /** The certificate the core made on its first start, as PEM text, read from its directory. */
  certificate(): string {
    return fs.readFileSync(path.join(this.out, 'certificate.pem'), 'utf8')
  }

  /**
   * A new page at phone width, its base URL the web UI. Its browser trusts this core's certificate
   * by its pinned fingerprint, never by ignoring certificate errors in general (see `browserArgs`).
   */
  async phone(): Promise<Page> {
    this.browser ??= await chromium.launch({ args: browserArgs(keyPin(this.certificate())) })
    const context = await this.browser.newContext({ ...devices['Pixel 7'], baseURL: this.url })
    return context.newPage()
  }

  /** A GET of the REST API over HTTPS, trusting only this core's certificate. */
  get(apiPath: string): Promise<{ status: number; body: unknown }> {
    return new Promise((resolve, reject) => {
      const request = https.get(
        { host: '127.0.0.1', port: this.httpsPort, path: apiPath, servername: 'router.local', ca: this.certificate() },
        (response) => {
          let text = ''
          response.setEncoding('utf8')
          response.on('data', (chunk) => (text += chunk))
          response.on('end', () => resolve({ status: response.statusCode ?? 0, body: text ? JSON.parse(text) : null }))
        },
      )
      request.on('error', reject)
    })
  }

  async stop() {
    // Each page's context first: closing one is what lets Playwright keep its trace.
    for (const context of this.browser?.contexts() ?? []) await context.close()
    await this.browser?.close()
    await this.stopCore()
    this.simulator?.kill('SIGTERM')
    fs.rmSync(this.sockets, { recursive: true, force: true })
  }

  private spawnCore() {
    const log = `core-${++this.coreStarts}.log`
    const web = ['--https', `127.0.0.1:${this.httpsPort}`, '--http', `127.0.0.1:${this.httpPort}`, '--ui', path.join(repo, 'web/dist')]
    return this.spawn('wrenway-core', ['--db', this.db, '--hal', this.halSocket, ...web], log)
  }

  private spawn(program: string, args: string[], logName: string) {
    const log = fs.openSync(path.join(this.out, logName), 'w')
    return spawn(path.join(bin, program), args, { stdio: ['ignore', log, log] })
  }
}

/**
 * How a test's browser is started. Every name reaches this computer, so `router.local` and any
 * address a test opens over plain HTTP land on this testbed's core, and nothing leaves it.
 *
 * The certificate is trusted by a pin, the one way Chromium offers short of the OS's store:
 * `--ignore-certificate-errors-spki-list` accepts a certificate only when the SHA-256 hash of its
 * public key is `pin`, so any other certificate still fails (e2e/certificate.spec.ts). The pin
 * is on the key, and Chromium checks nothing else of a certificate with that key, such as its
 * names; the core's Rust tests check those strictly, with a client that trusts the certificate.
 */
export function browserArgs(pin: string): string[] {
  return ['--host-resolver-rules=MAP * 127.0.0.1', `--ignore-certificate-errors-spki-list=${pin}`]
}

/** The base64 SHA-256 hash of a certificate's public key (its SPKI), as Chromium pins it. */
export function keyPin(certificatePem: string): string {
  const publicKey = new crypto.X509Certificate(certificatePem).publicKey.export({ type: 'spki', format: 'der' })
  return crypto.createHash('sha256').update(publicKey).digest('base64')
}

/** `test` with a testbed, started by each test as it needs. */
export const test = base.extend<{ testbed: Testbed }>({
  testbed: async ({}, use, testInfo) => {
    const testbed = await Testbed.create(testInfo.outputPath())
    await use(testbed)
    await testbed.stop()
  },
})

export { expect } from '@playwright/test'
