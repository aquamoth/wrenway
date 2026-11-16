// The testbed: what a test drives. Here it is backed by the hardware simulator: each test gets a
// fresh simulator and a fresh core (its own store), and drives the simulator through its command
// line, as a person or an agent would. Logs and the store stay in the test's output directory.
import { execFile, spawn, type ChildProcess } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import { test as base } from '@playwright/test'
import { until } from './ports'

export const repo = path.resolve(import.meta.dirname, '../..')
const bin = path.join(process.env.CARGO_TARGET_DIR ?? path.join(repo, 'target'), 'debug')
const run = promisify(execFile)

export class Testbed {
  /** Sockets live in a short temporary directory: a socket path must be under 108 bytes. */
  private readonly sockets = fs.mkdtempSync(path.join(os.tmpdir(), 'wrenway-e2e-'))
  readonly halSocket = path.join(this.sockets, 'hal.sock')
  readonly controlSocket = path.join(this.sockets, 'simulator.sock')
  readonly coreUrl = `http://127.0.0.1:${process.env.WRENWAY_E2E_CORE_PORT}`
  private simulator?: ChildProcess
  private core?: ChildProcess
  private coreStarts = 0

  constructor(private readonly out: string) {}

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

  /** Starts the core on the store of this test. Resolves once its API answers. */
  async startCore() {
    this.core = this.spawnCore()
    await until('the core to answer', async () => (await fetch(`${this.coreUrl}/api/v1/devices`)).ok)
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

  async stop() {
    await this.stopCore()
    this.simulator?.kill('SIGTERM')
    fs.rmSync(this.sockets, { recursive: true, force: true })
  }

  private spawnCore() {
    const log = `core-${++this.coreStarts}.log`
    const db = path.join(this.out, 'store.sqlite')
    const listen = `127.0.0.1:${process.env.WRENWAY_E2E_CORE_PORT}`
    return this.spawn('wrenway-core', ['--db', db, '--hal', this.halSocket, '--listen', listen], log)
  }

  private spawn(program: string, args: string[], logName: string) {
    fs.mkdirSync(this.out, { recursive: true })
    const log = fs.openSync(path.join(this.out, logName), 'w')
    return spawn(path.join(bin, program), args, { stdio: ['ignore', log, log] })
  }
}

/** `test` with a running testbed, and `baseURL` set to the Vite dev server. */
export const test = base.extend<{ testbed: Testbed }>({
  baseURL: async ({}, use) => use(process.env.WRENWAY_E2E_UI_URL),
  testbed: async ({}, use, testInfo) => {
    const testbed = new Testbed(testInfo.outputPath())
    await use(testbed)
    await testbed.stop()
  },
})

export { expect } from '@playwright/test'
