// End-to-end tests: the web UI at phone width against the real core on the hardware simulator.
// `pnpm test:e2e` builds the Rust binaries, starts Vite once, and gives each test a fresh
// simulator and core (e2e/testbed.ts). Results stay in ../test-results/e2e/.
import { defineConfig, devices } from '@playwright/test'

export default defineConfig({
  testDir: 'e2e',
  globalSetup: './e2e/global-setup.ts',
  // Every test's core listens on the one port Vite forwards to, so tests run one at a time.
  workers: 1,
  fullyParallel: false,
  forbidOnly: true,
  timeout: 30_000,
  outputDir: '../test-results/e2e/artifacts',
  reporter: [
    ['list'],
    ['junit', { outputFile: '../test-results/e2e/junit.xml' }],
    ['html', { outputFolder: '../test-results/e2e/report', open: 'never' }],
  ],
  use: {
    ...devices['Pixel 7'],
    trace: 'retain-on-failure',
  },
})
