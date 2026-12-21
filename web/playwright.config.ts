// End-to-end tests: the web UI at phone width against the real core on the hardware simulator.
// `pnpm test:e2e` builds the Rust binaries and the web UI, and gives each test a fresh simulator
// and core of its own (e2e/testbed.ts), on free ports. The core serves the built web UI over
// HTTPS; pages come from `testbed.phone()`, whose browser pins that core's certificate. Results
// stay in ../test-results/e2e/.
import { availableParallelism } from 'node:os'
import { defineConfig } from '@playwright/test'

export default defineConfig({
  testDir: 'e2e',
  globalSetup: './e2e/global-setup.ts',
  // Several tests at once, each on a testbed of its own: up to 8, and no more than the computer
  // has processors (a CI runner has 4).
  workers: Math.min(8, availableParallelism()),
  forbidOnly: true,
  timeout: 30_000,
  outputDir: '../test-results/e2e/artifacts',
  reporter: [
    ['list'],
    ['junit', { outputFile: '../test-results/e2e/junit.xml' }],
    ['html', { outputFolder: '../test-results/e2e/report', open: 'never' }],
  ],
  use: {
    trace: 'retain-on-failure',
  },
  projects: [
    { name: 'parallel', grepInvert: /@timing/, fullyParallel: true },
    // The tests tagged @timing check timings, such as a change reaching another page within a
    // second: one at a time, once the rest are done, so nothing else loads the computer meanwhile.
    { name: 'timing', grep: /@timing/, workers: 1, dependencies: ['parallel'] },
  ],
})
