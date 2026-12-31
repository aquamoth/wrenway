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
import { chromium, devices, expect, test as base, type Browser, type BrowserContext, type Page } from '@playwright/test'
import { canConnect, holdPorts, holdUdpPort, until, type Held } from './ports'

export const repo = path.resolve(import.meta.dirname, '../..')
const bin = path.join(process.env.CARGO_TARGET_DIR ?? path.join(repo, 'target'), 'debug')
const exe = process.platform === 'win32' ? '.exe' : ''
const run = promisify(execFile)

/** Vite's own script, run with Node: `node_modules/.bin/vite` is a shell script, which Windows can't run. */
export const vite = path.join(repo, 'web/node_modules/vite/bin/vite.js')

/**
 * How the core reaches the simulator, and the simulator's subcommands reach it: a Unix socket, or TCP
 * on the loopback. The default is each platform's own, as the programs': TCP on Windows, which has no
 * Unix sockets for them. A spec runs over the other with `test.use({ transport: 'tcp' })`.
 */
export type Transport = 'unix' | 'tcp'
export const DEFAULT_TRANSPORT: Transport = process.platform === 'win32' ? 'tcp' : 'unix'

/**
 * The time zone of a test's browsers, as an IANA name: Playwright sets it, so a test never depends on
 * the computer's own. The password step sends it to the appliance, which tells the time of day in it
 * from then on; until the password is saved it tells UTC.
 */
export const DEFAULT_TIME_ZONE = 'UTC'

/** Where the HAL's socket and the simulator's control socket are, as `--socket` and `--control` take them. */
interface Sockets {
  hal: string
  control: string
  /** Resolves whether something answers on the control socket. */
  controlAnswers: () => Promise<boolean>
  /** A temporary directory to remove at the end, for Unix sockets. */
  dir?: string
  /** For TCP, its ports, held until the simulator listens on them. */
  held?: Held
}

async function sockets(transport: Transport): Promise<Sockets> {
  if (transport === 'tcp') {
    const held = await holdPorts(2)
    const [hal, control] = held.ports
    return { hal: `tcp:127.0.0.1:${hal}`, control: `tcp:127.0.0.1:${control}`, controlAnswers: () => canConnect(control), held }
  }
  // In a short temporary directory: a socket path must be under 108 bytes.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'wrenway-e2e-'))
  const control = path.join(dir, 'simulator.sock')
  return { hal: path.join(dir, 'hal.sock'), control, controlAnswers: async () => fs.existsSync(control), dir }
}

/** The admin password the testbed saves and signs in with, unless a test names another. */
export const PASSWORD = 'otter-maple-canyon-ember-417'

/** The session cookie's name, as the core sets it. */
export const SESSION_COOKIE = '__Host-wrenway-session'

/**
 * A Chromium browser and the self-signed certificate its key pin trusts, reused across tests in
 * one Playwright worker so each test opens a fresh BrowserContext instead of launching a new
 * browser. Tests whose core generates a different certificate (such as after a factory reset)
 * fall back to a per-test browser automatically because the new certificate's key pin won't match.
 */
interface WorkerBrowser {
  cert?: string
  key?: string
  pin?: string
  browser?: Browser
}

export class Testbed {
  private simulator?: ChildProcess
  private core?: ChildProcess
  private coreStarts = 0
  /** While held (`holdCore`), a core that stopped to start again waits here for `releaseCore`. */
  private held?: { start?: () => void }
  private simulatorStarts = 0
  private browser?: Browser
  /** Every per-test browser started, each trusting the certificates the core had by then (`phone`). */
  private browsers: Browser[] = []
  /** Contexts opened on the worker's shared browser by this test, closed in `stop`. */
  private sharedContexts: BrowserContext[] = []
  /** The key pins of every certificate the core has had, which the newest browser trusts. */
  private pins: string[] = []
  /** The testbed's own session, once `savePassword` gave it one. */
  private session?: string

  /**
   * The core's ports, picked free once, so a restarted core is at the same address, and held until
   * the core first starts (`corePorts`); and the port the simulator's switches, access points and
   * printers answer SNMP on, and the core reads them on, held on 127.0.0.1 for the testbed's life
   * (`snmp`; they answer on 127.0.3.x), so that tests running at once, and the testbeds of several
   * checkouts, never meet on the loopback.
   */
  private constructor(
    private readonly out: string,
    private readonly sockets: Sockets,
    private readonly corePorts: Held,
    private readonly snmp: Held,
    private readonly switchWeb: Held,
    readonly timeZone: string,
    private readonly shared?: WorkerBrowser,
  ) {}

  get httpsPort() {
    return this.corePorts.ports[0]
  }

  get httpPort() {
    return this.corePorts.ports[1]
  }

  get snmpPort() {
    return this.snmp.ports[0]
  }

  /**
   * The ports a GS1900 the simulator runs serves its web UI on (`gs1900`), HTTPS and HTTP, and the
   * port a Zyxel NWA it runs serves its CLI on over SSH (`zyxel-nwa`), which the core reaches them on:
   * held on 127.0.0.1 for the testbed's life, as the SNMP port.
   */
  get switchWebPorts() {
    const [https, http, ssh] = this.switchWeb.ports
    return ['--switch-https-port', String(https), '--switch-http-port', String(http), '--access-point-ssh-port', String(ssh)]
  }

  static async create(out: string, transport: Transport = DEFAULT_TRANSPORT, timeZone = DEFAULT_TIME_ZONE, shared?: WorkerBrowser) {
    fs.mkdirSync(out, { recursive: true })
    return new Testbed(out, await sockets(transport), await holdPorts(2), await holdUdpPort(), await holdPorts(3), timeZone, shared)
  }

  /** The web UI and the REST API over HTTPS, at the appliance's own name. */
  get url() {
    return `https://router.local:${this.httpsPort}`
  }

  /** The core's store; it keeps its certificate next to it. */
  get db() {
    return path.join(this.out, 'store.sqlite')
  }

  /** Where the simulator publishes the example plugin, and the core finds it (`plugin-list`). */
  get plugins() {
    return path.resolve(this.out, 'plugins')
  }

  /** Where the simulator publishes the releases of Wrenway, and the core finds them (`release publish`). */
  get releases() {
    return path.resolve(this.out, 'releases')
  }

  /** Where the simulator publishes the makers' firmware, and the core looks for it (`device-firmware`). */
  get deviceFirmware() {
    return path.resolve(this.out, 'device-firmware')
  }

  /** Where the simulator publishes the lists of names a plugin has refused, and the core fetches them (`name-lists`). */
  get nameLists() {
    return path.resolve(this.out, 'lists-on-the-web')
  }

  /** A simulator, then a core connected to it. */
  async start() {
    await this.startSimulator()
    await this.startCore()
  }

  /**
   * The simulator, with `wrenway-sim run` options. Resolves once its control socket answers. It
   * knows where this testbed's core serves HTTPS, so a device's browser reaches it (`phone({ device })`).
   */
  async startSimulator(options: string[] = []) {
    const log = ++this.simulatorStarts === 1 ? 'simulator.log' : `simulator-${this.simulatorStarts}.log`
    const run = ['run', '--core-https', `127.0.0.1:${this.httpsPort}`, '--snmp-port', String(this.snmpPort), '--plugins', this.plugins, '--releases', this.releases, '--device-firmware', this.deviceFirmware, '--name-lists', this.nameLists, ...this.switchWebPorts, ...options]
    await this.sockets.held?.release()
    this.simulator = this.spawn('wrenway-sim', ['--socket', this.sockets.hal, '--control', this.sockets.control, ...run], log)
    await until('the simulator', this.sockets.controlAnswers)
  }

  /**
   * Stops the simulator and starts a fresh one on the same sockets, as a HAL that its service
   * manager restarted: the core connects to it again by itself. The fresh one knows none of the old
   * one's leases or upstreams, and its clock tells the computer's time again.
   */
  async restartSimulator(options: string[] = []) {
    const simulator = this.simulator
    if (simulator && simulator.exitCode === null) {
      // Once it has stopped, its sockets are gone (it removes a Unix socket's file as it stops), so the
      // new one's control socket is the one waited for.
      const exited = new Promise((resolve) => simulator.once('exit', resolve))
      simulator.kill('SIGTERM')
      await exited
    }
    await this.startSimulator(options)
  }

  /**
   * Starts the core on the store of this test. Resolves once its API answers over HTTPS, with or
   * without a session.
   */
  async startCore() {
    await this.corePorts.release()
    const core = this.spawnCore()
    this.core = core
    let exited: number | null = null
    await until('the core to answer', async () => {
      if (core.exitCode !== null) {
        exited = core.exitCode
        return true
      }
      return [200, 401].includes((await this.get('/api/v1/setup')).status)
    })
    if (exited !== null) throw new Error(`wrenway-core exited with ${exited} before answering`)
  }

  /** Starts the core and resolves with its exit code, for a core that is expected to stop. */
  async coreExitCode(): Promise<number | null> {
    await this.corePorts.release()
    const core = this.spawnCore()
    return new Promise((resolve) => core.once('exit', (code) => resolve(code)))
  }

  /**
   * Resolves with the running core's exit code once it has stopped by itself, as after a factory
   * reset.
   */
  coreStopped(): Promise<number | null> {
    return stoppedByItself(this.core)
  }

  /** Resolves with the simulator's exit code once it has stopped by itself, as a box that was turned off. */
  simulatorStopped(): Promise<number | null> {
    return stoppedByItself(this.simulator)
  }

  async stopCore() {
    const core = this.core
    this.core = undefined
    if (!core || core.exitCode !== null) return
    const exited = new Promise((resolve) => core.once('exit', resolve))
    // A frozen core hears SIGTERM only once it runs again.
    if (process.platform !== 'win32') core.kill('SIGCONT')
    core.kill('SIGTERM')
    await exited
  }

  /**
   * Freezes the core (SIGSTOP), as a link that dies without closing anything looks to a browser: its
   * connections stay open, and nothing more comes over them, not even the socket's heartbeat. New
   * connections are taken in by the kernel and wait. `thawCore` lets it run on. Not on Windows,
   * which has no such signals.
   */
  freezeCore() {
    this.core?.kill('SIGSTOP')
  }

  thawCore() {
    this.core?.kill('SIGCONT')
  }

  async restartCore() {
    await this.stopCore()
    await this.startCore()
  }

  /**
   * Holds the core's next start once it stopped to start again (exit code 4), as a box that takes a
   * while to come back from its disk: it starts at `releaseCore`, so a test sees what a page shows
   * meanwhile.
   */
  holdCore() {
    this.held = {}
  }

  releaseCore() {
    const start = this.held?.start
    this.held = undefined
    start?.()
  }

  /** Runs a simulator subcommand, as `wrenway-sim <args>`, and gives its output. Throws when it fails. */
  async sim(...args: string[]): Promise<string> {
    const { stdout } = await run(path.join(bin, `wrenway-sim${exe}`), ['--control', this.sockets.control, ...args])
    return stdout
  }

  /** What the running core has logged so far: its stderr and stdout, without colours or times. */
  coreLog(): string {
    return fs.readFileSync(path.join(this.out, `core-${this.coreStarts}.log`), 'utf8')
  }

  /** The certificate the core made on its first start, as PEM text, read from its directory. */
  certificate(): string {
    return fs.readFileSync(path.join(this.out, 'certificate.pem'), 'utf8')
  }

  /**
   * A new page at phone width, its base URL the web UI: a new device. Its browser trusts this
   * core's certificate by its pinned fingerprint, never by ignoring certificate errors in general
   * (see `browserArgs`).
   *
   * It has no session, as a device that never signed in. With `signedIn`, it signs in to a session
   * of its own first, as if someone had typed the admin password on it (`savePassword` must have
   * saved it).
   *
   * Its requests come from `127.0.0.1`, which is no device's address, so the core can't tell which
   * device it is on. With `device`, the hardware address of a device that has a lease (`device()`),
   * it is a browser on that device: it reaches the core through the port `wrenway-sim browse` opens
   * for it, which carries its connections on from the device's address, so the core takes it for
   * that device, by the source address alone.
   *
   * With `onlyThisCertificate`, its browser is a new one that trusts the core's certificate of now
   * alone, as an owner's browser that met the router only after a factory reset: a restore must keep
   * that certificate for the page to reach the router again.
   */
  async phone({ signedIn = false, device, onlyThisCertificate = false }: { signedIn?: boolean; device?: string; onlyThisCertificate?: boolean } = {}): Promise<Page> {
    // Otherwise a browser that trusts every certificate this core has had, as an owner's browser
    // that accepted each once.
    const certPem = this.certificate()
    const pin = keyPin(certPem)
    let browser: Browser
    let isShared = false
    if (this.shared && !this.shared.browser && (!this.shared.pin || this.shared.pin === pin)) {
      const keyPath = path.join(this.out, 'private-key.pem')
      if (fs.existsSync(keyPath)) {
        this.shared.cert = certPem
        this.shared.key = fs.readFileSync(keyPath, 'utf8')
        this.shared.pin = pin
        this.shared.browser = await launchBrowser(pin)
      }
    }
    if (this.shared?.browser && this.shared.pin === pin && (onlyThisCertificate || this.pins.every((p) => p === pin))) {
      if (!onlyThisCertificate && !this.pins.includes(pin)) this.pins.push(pin)
      browser = this.shared.browser
      isShared = true
    } else if (onlyThisCertificate) {
      browser = await launchBrowser(pin)
      this.browsers.push(browser)
    } else {
      if (!this.pins.includes(pin) || !this.browser) {
        if (!this.pins.includes(pin)) this.pins.push(pin)
        this.browser = await launchBrowser(this.pins.join(','))
        this.browsers.push(this.browser)
      }
      browser = this.browser
    }
    const url = device ? await this.browse(device) : this.url
    // WRENWAY_E2E_VIDEO=<dir> records each phone's screen there, as a WebM once its page closes: to show
    // the owner a flow (docs/development.md).
    const video = process.env.WRENWAY_E2E_VIDEO
    const recordVideo = video ? { recordVideo: { dir: video, size: devices['Pixel 7'].viewport } } : {}
    const context = await browser.newContext({ ...devices['Pixel 7'], baseURL: url, timezoneId: this.timeZone, ...recordVideo })
    if (isShared) this.sharedContexts.push(context)
    if (signedIn) {
      const value = await this.newSession()
      await context.addCookies([{ name: SESSION_COOKIE, value, url, httpOnly: true, secure: true, sameSite: 'Strict' }])
    }
    return context.newPage()
  }

  /**
   * Saves the admin password (`PASSWORD`), as the password step does, with the time zone of the
   * testbed's browsers (`timeZone`), and keeps the session that gives for the testbed's own requests
   * (`get`, `request`).
   */
  async savePassword() {
    const { status, session } = await this.call('POST', '/api/v1/accounts', { spec: { password: PASSWORD, time_zone: this.timeZone } })
    if (status !== 201 || !session) throw new Error(`saving the password answered ${status}`)
    this.session = session
  }

  /**
   * Activates the appliance, as Activate on the Ready page does, saving the admin password first
   * unless `savePassword` already did. First boot is over then: a signed-in phone opens on the daily
   * view, and every device is routed as its access group says. This is how a test starts from an
   * appliance in daily use: `await testbed.activate()`, then `testbed.phone({ signedIn: true })`.
   * On a box with a radio of its own (#272) it confirms the confirm window Activate opens.
   */
  async activate() {
    if (!this.session) await this.savePassword()
    // With no internet port found, the owner chooses one on the Ready page: port 1 here (#488).
    const { items: [wan] } = (await this.get('/api/v1/wans')).body as { items: { id: string; spec: { port: number | null } }[] }
    if (wan.spec.port === null) await this.request('PATCH', `/api/v1/wans/${wan.id}`, { spec: { port: 1 } })
    const { status } = await this.call('POST', '/api/v1/setup/activate')
    if (status !== 201) throw new Error(`activating answered ${status}`)
    // On a box with a radio of its own, Activate puts the household's Wi-Fi in place of the setup
    // Wi-Fi under the confirm window: confirmed here, as the owner's page does once it reaches the
    // router over the household's Wi-Fi. Without one there is no window.
    await until('the activation to be confirmed', async () => {
      const pending = await this.get('/api/v1/changesets/pending')
      if (pending.status === 404) return true
      const { id } = pending.body as { id: string }
      return (await this.request('POST', '/api/v1/changesets/pending/confirm', { id })).status === 204
    })
  }

  /**
   * A device on the network: it asks the simulator for an address as `hostname`, and once the core
   * lists it, it is moved to the access group `group` (by id, such as `home`) unless it stays in
   * Untrusted, where every new device lands. Resolves with the device's id. Moving needs a session
   * once the password is saved: call `savePassword` or `activate` first. This is how a test starts
   * from an appliance with devices in groups: `await testbed.activate()`, then
   * `await testbed.device('02:00:00:00:00:01', 'tablet', 'home')`.
   */
  async device(hardwareAddress: string, hostname: string, group?: string): Promise<string> {
    await this.sim('lease', hardwareAddress, '--hostname', hostname)
    let id: string | undefined
    await until(`the core to list ${hardwareAddress}`, async () => {
      const { body } = await this.get('/api/v1/devices')
      const items = (body as { items?: { id: string; status: { hardware_addresses: string[] } }[] }).items ?? []
      id = items.find((d) => d.status.hardware_addresses.includes(hardwareAddress))?.id
      return id !== undefined
    })
    if (group) {
      const { status } = await this.request('PATCH', `/api/v1/devices/${id}`, { spec: { group } })
      if (status !== 200) throw new Error(`moving ${hostname} to ${group} answered ${status}`)
    }
    return id!
  }

  /**
   * Something with a fixed address that answers SNMP from `ipAddress` on the computer's loopback, as
   * a `kind` of `model` named `name`, with the hardware address `hardwareAddress`, does
   * (`wrenway-sim snmp`). It never asks for an address, but the core hears it online at `ipAddress`,
   * and asks it there what it is, until `testbed.sim('leave', hardwareAddress)` unplugs it: a switch
   * or an access point shows up by itself. `await testbed.answering('switch', '127.0.3.10',
   * '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')`.
   */
  async answering(kind: 'switch' | 'access-point' | 'printer', ipAddress: string, hardwareAddress: string, name: string, model: string) {
    await this.sim('snmp', kind, ipAddress, hardwareAddress, '--name', name, '--model', model)
  }

  /**
   * A GS1900-10HP as it comes from the factory answers SNMP from `ipAddress` on the computer's loopback,
   * with the hardware address `hardwareAddress`, and serves its web UI there (`wrenway-sim gs1900`):
   * the core finds it, named GS1900, and offers to adopt it.
   */
  async gs1900(ipAddress: string, hardwareAddress: string) {
    await this.sim('gs1900', ipAddress, hardwareAddress)
  }

  /**
   * An OpenWrt switch at its first boot is plugged into the box's port `port`, with the hardware
   * address `hardwareAddress` (`wrenway-sim openwrt`): at its factory address, 192.168.1.1, where the
   * core finds it through the simulator's HAL, named for its hardware address, and offers to adopt it
   * over its ubus, served on the switch HTTPS port at an address of the loopback of its own.
   */
  async openwrt(hardwareAddress: string, port: number) {
    await this.sim('openwrt', hardwareAddress, '--port', String(port))
  }

  /**
   * A Zyxel NWA50AX PRO at its factory settings, with the hardware address `hardwareAddress` and the
   * password on its label `label`, is plugged into the box's port `port` (`wrenway-sim zyxel-nwa`): it
   * asks for a lease with its hostname, by which the core recognises it, and serves its CLI over SSH
   * there on the access point SSH port.
   */
  async zyxelNwa(hardwareAddress: string, port: number, label: string) {
    await this.sim('zyxel-nwa', hardwareAddress, '--port', String(port), '--label', label)
  }

  /**
   * The switch or access point named `name`, as the REST API lists it, once the core has heard it and
   * asked it what it is. Needs a session once the password is saved.
   */
  async found(name: string): Promise<{ id: string; spec: { name: string } }> {
    type Item = { id: string; spec: { name: string } }
    const named = async () => ((await this.get('/api/v1/infrastructure')).body as { items?: Item[] }).items?.find((i) => i.spec.name === name)
    await expect.poll(named, { message: `${name} is found` }).toBeTruthy()
    return (await named())!
  }

  /**
   * The owner trusts the switch or access point named `name`, once it is found: from Activate on a new
   * one waits for that (#487). Resolves with its id.
   */
  async trust(name: string): Promise<string> {
    const { id } = await this.found(name)
    const { status } = await this.request('PATCH', `/api/v1/infrastructure/${id}`, { spec: { trusted: true } })
    if (status !== 200) throw new Error(`trusting ${name} answered ${status}`)
    return id
  }

  /**
   * The switch or access point with the id `id`, as the REST API lists it, is set up by hand as its
   * steps say: it answers the router's SNMP community, read-only, and no longer `public` (#194,
   * `wrenway-sim community`), and, unless `management` is false, its management is on the
   * Infrastructure network's VLAN, as its last step says (#199, `wrenway-sim management`), once the
   * router hears it there. Then its check passes, as long as no port of it differs from its steps.
   * Until then it answers `public`, read-write, as many come, and its check fails. Needs a session
   * once the password is saved.
   */
  async setUpByHand(id: string, { management = true }: { management?: boolean } = {}) {
    type Item = {
      status: { hardware_address?: string | null; hand_setup?: { snmp_community?: string | null; infrastructure_vlan?: number | null } | null }
    }
    let item!: Item
    const community = async () => {
      item = (await this.get(`/api/v1/infrastructure/${id}`)).body as Item
      return item.status.hand_setup?.snmp_community
    }
    await expect.poll(community, { message: 'the router picked its SNMP community' }).toBeTruthy()
    await this.sim('community', item.status.hardware_address!, item.status.hand_setup!.snmp_community!)
    const vlan = item.status.hand_setup?.infrastructure_vlan
    if (management && vlan != null) await this.moveManagement(id, vlan)
  }

  /**
   * The switch or access point with the id `id` has its management moved onto `vlan` (none: back on the
   * LAN untagged), as its last step says (#199, `wrenway-sim management`): this resolves once the
   * router holds it there, by its `management_vlan` anomaly. Needs a session once the password is saved.
   */
  async moveManagement(id: string, vlan?: number) {
    type Item = { status: { hardware_address?: string | null } }
    const item = (await this.get(`/api/v1/infrastructure/${id}`)).body as Item
    await this.sim('management', item.status.hardware_address!, ...(vlan == null ? [] : [String(vlan)]))
    const untagged = async () => ((await this.get('/api/v1/anomalies')).body as { items: { id: string }[] }).items.some((a) => a.id === `management_vlan:${id}`)
    await expect.poll(untagged, { message: `the router hears ${id}'s management ${vlan == null ? 'untagged' : `on VLAN ${vlan}`}` }).toBe(vlan == null)
  }

  /** The web UI's address for a browser on the device with this hardware address, from `wrenway-sim browse`. */
  private async browse(hardwareAddress: string): Promise<string> {
    const { port } = JSON.parse(await this.sim('browse', hardwareAddress)) as { port: number }
    return `https://router.local:${port}`
  }

  /** Signs the testbed's own requests in with `PASSWORD`, when a page saved it rather than `savePassword`. */
  async signIn() {
    this.session = await this.newSession()
  }

  /** A GET of the REST API over HTTPS, trusting only this core's certificate, with the testbed's session if it has one. */
  get(apiPath: string): Promise<{ status: number; body: unknown }> {
    return this.request('GET', apiPath)
  }

  /** A request to the REST API, as `get`; a write carries the anti-forgery header, as the web UI's do. */
  async request(method: string, apiPath: string, body?: unknown): Promise<{ status: number; body: unknown }> {
    const { status, body: answer } = await this.call(method, apiPath, body)
    return { status, body: answer }
  }

  /**
   * Restores a configuration file through the REST API, as a form with the file and `fields`
   * (`password`, and `file_password` or `another_box` when needed), at `apiPath`, with the testbed's
   * session if it has one. Once answered 202, the core stops, and the testbed starts it again, as its
   * unit does.
   */
  upload(apiPath: string, file: Buffer, fields: Record<string, string>): Promise<{ status: number; body: unknown }> {
    const boundary = `wrenway-${crypto.randomUUID()}`
    const part = (name: string, extra = '') => `--${boundary}\r\nContent-Disposition: form-data; name="${name}"${extra}\r\n\r\n`
    const body = Buffer.concat([
      Buffer.from(part('file', '; filename="configuration.age"')),
      file,
      Buffer.from('\r\n'),
      ...Object.entries(fields).map(([name, value]) => Buffer.from(`${part(name)}${value}\r\n`)),
      Buffer.from(`--${boundary}--\r\n`),
    ])
    const headers: Record<string, string> = { 'wrenway-anti-forgery': '1', 'content-type': `multipart/form-data; boundary=${boundary}` }
    if (this.session) headers.cookie = `${SESSION_COOKIE}=${this.session}`
    return new Promise((resolve, reject) => {
      const request = https.request(
        { method: 'POST', host: '127.0.0.1', port: this.httpsPort, path: apiPath, servername: 'router.local', ca: this.certificate(), headers },
        (response) => {
          let text = ''
          response.setEncoding('utf8')
          response.on('data', (chunk) => (text += chunk))
          response.on('end', () => resolve({ status: response.statusCode ?? 0, body: text ? JSON.parse(text) : null }))
        },
      )
      request.on('error', reject)
      request.end(body)
    })
  }

  /**
   * Downloads the configuration file through the REST API with `password`, with the testbed's
   * session, as the Settings tab does.
   */
  download(password = PASSWORD): Promise<Buffer> {
    const headers: Record<string, string> = { 'wrenway-anti-forgery': '1', 'content-type': 'application/json' }
    if (this.session) headers.cookie = `${SESSION_COOKIE}=${this.session}`
    return new Promise((resolve, reject) => {
      const request = https.request(
        { method: 'POST', host: '127.0.0.1', port: this.httpsPort, path: '/api/v1/system/configuration', servername: 'router.local', ca: this.certificate(), headers },
        (response) => {
          const chunks: Buffer[] = []
          response.on('data', (chunk: Buffer) => chunks.push(chunk))
          response.on('end', () => (response.statusCode === 200 ? resolve(Buffer.concat(chunks)) : reject(new Error(`downloading answered ${response.statusCode}`))))
        },
      )
      request.on('error', reject)
      request.end(JSON.stringify({ password }))
    })
  }

  /** Forgets the testbed's own session, as after a restore that brought other sessions. */
  signOut() {
    this.session = undefined
  }

  /** Signs in to a new session of the root account, and gives its token. */
  private async newSession(): Promise<string> {
    const { status, session } = await this.call('POST', '/api/v1/accounts/root/sessions', { password: PASSWORD })
    if (status !== 204 || !session) throw new Error(`signing in answered ${status}`)
    return session
  }

  private call(method: string, apiPath: string, body?: unknown): Promise<{ status: number; body: unknown; session?: string }> {
    const headers: Record<string, string> = {}
    if (this.session) headers.cookie = `${SESSION_COOKIE}=${this.session}`
    if (method !== 'GET') headers['wrenway-anti-forgery'] = '1'
    if (body !== undefined) headers['content-type'] = 'application/json'
    return new Promise((resolve, reject) => {
      const request = https.request(
        { method, host: '127.0.0.1', port: this.httpsPort, path: apiPath, servername: 'router.local', ca: this.certificate(), headers },
        (response) => {
          let text = ''
          response.setEncoding('utf8')
          response.on('data', (chunk) => (text += chunk))
          response.on('end', () => {
            const cookie = response.headers['set-cookie']?.find((c) => c.startsWith(`${SESSION_COOKIE}=`))
            const session = cookie?.split(';')[0].slice(SESSION_COOKIE.length + 1)
            resolve({ status: response.statusCode ?? 0, body: text ? JSON.parse(text) : null, session })
          })
        },
      )
      request.on('error', reject)
      request.end(body === undefined ? undefined : JSON.stringify(body))
    })
  }

  async stop() {
    // Each page's context first: closing one is what lets Playwright keep its trace.
    for (const context of this.sharedContexts) await context.close()
    this.sharedContexts = []
    for (const browser of this.browsers) {
      for (const context of browser.contexts()) await context.close()
      await browser.close()
    }
    await this.stopCore()
    this.simulator?.kill('SIGTERM')
    if (this.sockets.dir) fs.rmSync(this.sockets.dir, { recursive: true, force: true })
    await Promise.all([this.sockets.held?.release(), this.corePorts.release(), this.snmp.release(), this.switchWeb.release()])
  }

  /**
   * Starts the core. When it exits with 4, as after a restore, it is started again, as its unit on the
   * box does, unless the test stopped it.
   */
  private spawnCore() {
    const startNumber = ++this.coreStarts
    if (startNumber === 1 && this.shared?.cert && this.shared?.key) {
      const certPath = path.join(this.out, 'certificate.pem')
      const keyPath = path.join(this.out, 'private-key.pem')
      if (!fs.existsSync(certPath) && !fs.existsSync(keyPath)) {
        fs.writeFileSync(keyPath, this.shared.key, { mode: 0o600 })
        fs.writeFileSync(certPath, this.shared.cert)
      }
    }
    const log = `core-${startNumber}.log`
    const web = ['--https', `127.0.0.1:${this.httpsPort}`, '--http', `127.0.0.1:${this.httpPort}`, '--ui', path.join(repo, 'web/dist')]
    // The simulator's switches answer SNMP on a port of the testbed's own.
    const snmp = ['--snmp-port', String(this.snmpPort), ...this.switchWebPorts]
    // A plugin's update is on trial for a moment, not a minute.
    const plugins = ['--plugins-from', this.plugins, '--plugin-trial', '2']
    const core = this.spawn('wrenway-core', ['--db', this.db, '--hal', this.sockets.hal, ...web, ...snmp, ...plugins, '--releases-from', this.releases, '--device-firmware-from', this.deviceFirmware, '--name-lists-from', this.nameLists], log)
    core.once('exit', (code) => {
      if (code !== 4 || this.core !== core) return
      const start = () => void (this.core = this.spawnCore())
      if (this.held) this.held.start = start
      else start()
    })
    return core
  }

  private spawn(program: string, args: string[], logName: string) {
    const log = fs.openSync(path.join(this.out, logName), 'w')
    return spawn(path.join(bin, `${program}${exe}`), args, { stdio: ['ignore', log, log] })
  }
}

/** Resolves with `child`'s exit code once it has exited. */
function stoppedByItself(child: ChildProcess | undefined): Promise<number | null> {
  if (!child) throw new Error('it was never started')
  if (child.exitCode !== null || child.signalCode !== null) return Promise.resolve(child.exitCode)
  return new Promise((resolve) => child.once('exit', (code) => resolve(code)))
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

/**
 * A browser that trusts the certificates with these keys. It draws WebGL, as the map does floor plans
 * (#419), without a graphics card, and without a desktop: one it can't open leaves it with no WebGL.
 */
function launchBrowser(pins: string): Promise<Browser> {
  return chromium.launch({ args: [...browserArgs(pins), '--enable-unsafe-swiftshader'], env: { ...process.env, DISPLAY: undefined } })
}

/** The base64 SHA-256 hash of a certificate's public key (its SPKI), as Chromium pins it. */
export function keyPin(certificatePem: string): string {
  const publicKey = new crypto.X509Certificate(certificatePem).publicKey.export({ type: 'spki', format: 'der' })
  return crypto.createHash('sha256').update(publicKey).digest('base64')
}

/**
 * `test` with a testbed, started by each test as it needs, over `transport` (the platform's own unless a
 * spec says), with its browsers in `timeZone` (UTC unless a spec says, such as
 * `test.use({ timeZone: 'America/New_York' })`).
 */
export const test = base.extend<{ testbed: Testbed; transport: Transport; timeZone: string }, { workerBrowser: WorkerBrowser }>({
  transport: [DEFAULT_TRANSPORT, { option: true }],
  timeZone: [DEFAULT_TIME_ZONE, { option: true }],
  workerBrowser: [
    // eslint-disable-next-line no-empty-pattern
    async ({}, use) => {
      const shared: WorkerBrowser = {}
      await use(shared)
      await shared.browser?.close()
    },
    { scope: 'worker' },
  ],
  testbed: async ({ transport, timeZone, workerBrowser }, use, testInfo) => {
    const testbed = await Testbed.create(testInfo.outputPath(), transport, timeZone, workerBrowser)
    await use(testbed)
    await testbed.stop()
  },
})

export { expect }

/** The access groups, in the order the core lists them, each with a subnet of its own. */
const GROUPS = ['home', 'visitors', 'untrusted', 'black_hole'] as const

/**
 * The networks area as the core hands it to the simulator: the WAN port (`null` for none), the
 * LAN subnet the core picked, a random 192.168.x.0/24 with the appliance on its first address,
 * each access group's subnet, picked the same way, with its group VLAN from Activate on (10, 20, 30
 * and 40, in the groups' order; none before), and the Infrastructure network's subnet, picked the
 * same way, with its VLAN, 99, before Activate too. No port is a trunk (`trunks`): no switch here is
 * one the core knows on a port of the box.
 */
export function networksArea(wan: number | null, activated = false) {
  const appliance = () => expect.stringMatching(/^192\.168\.\d{1,3}\.1$/)
  const groups = GROUPS.map((id, i) => ({ id, address: appliance(), prefix: 24, vlan: activated ? 10 * (i + 1) : null }))
  const infrastructure = { id: 'infrastructure', address: appliance(), prefix: 24, vlan: 99 }
  return { wan, lan_address: appliance(), lan_prefix: 24, groups: [...groups, infrastructure], trunks: [] }
}

/**
 * The DHCP area as the core hands it to the simulator: the ports it serves, and from Activate on
 * (`served` given) the devices it serves from each access group's subnet, by hardware address,
 * and how long its leases last: 2 minutes on the LAN subnet, 4 on a group subnet. Before Activate
 * it serves every device from the LAN subnet. A device it lists in no group, a newcomer, it serves
 * from Untrusted's subnet from Activate on (#206), from the LAN subnet before. The trusted switches
 * and access points (`trusted`, none unless given) it serves from the Infrastructure network's
 * subnet, before Activate too. From Activate on every other DHCP server is blocked (#312). Before
 * it, while another DHCP server hands out addresses on a LAN port (`other`), that server is blocked
 * too, the appliance serves nobody on the LAN untagged, and it holds an address on each port of
 * `other.hold`, where that server's range is private (#318). Before Activate the HAL listens for
 * another DHCP server on each VLAN the appliance uses (10, 20, 30, 40 and 99), and while one answers
 * there (`onVlan`) the appliance serves nobody at all (#319).
 */
export function dhcpArea(ports: number[], served?: Partial<Record<(typeof GROUPS)[number], string[]>>, trusted: string[] = [], other?: { hold: number[] }, onVlan = false) {
  const groups = served ? GROUPS.map((id) => ({ id, devices: served[id] ?? [] })) : []
  return {
    ports,
    groups: [...groups, { id: 'infrastructure', devices: trusted }],
    lan_lease_seconds: 120,
    group_lease_seconds: 240,
    newcomers: served ? 'untrusted' : null,
    block_other_servers: served !== undefined || other !== undefined,
    quiet_untagged: other !== undefined,
    hold_addresses: other?.hold ?? [],
    listen_vlans: served ? [] : [10, 20, 30, 40, 99],
    quiet_everywhere: onVlan,
    reserved: [],
  }
}

/**
 * The RADIUS area as the core hands it to the simulator: the secret the appliance picked (24 letters
 * and digits), the switches and access points that may ask (none trusted here), and from Activate on
 * (`served` given) each device the DHCP server serves from its group's subnet on that group's VLAN
 * (10, 20, 30 and 40, as `networksArea` has them), with Untrusted's VLAN for anyone else. Before
 * Activate everyone is accepted with no VLAN.
 */
export function radiusArea(served?: Partial<Record<(typeof GROUPS)[number], string[]>>) {
  const vlan = (id: (typeof GROUPS)[number]) => 10 * (GROUPS.indexOf(id) + 1)
  const devices = GROUPS.flatMap((id) => (served?.[id] ?? []).map((address) => ({ hardware_address: address, vlan: vlan(id) })))
  devices.sort((a, b) => a.hardware_address.localeCompare(b.hardware_address))
  return { secret: expect.stringMatching(/^[a-z2-9]{24}$/), clients: [], devices, default_vlan: served ? vlan('untrusted') : null }
}
