// The web UI's unit tests (`pnpm test`, part of the web suite of `cargo xtask test`): plain logic, in
// Node, next to what it tests as `*.test.ts`. What a page does is the end-to-end tests' (e2e/).
// A config of its own, so the tests never start the dev server's HTTPS, which needs a core.
import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: { include: ['src/**/*.test.ts'], environment: 'node' },
})
