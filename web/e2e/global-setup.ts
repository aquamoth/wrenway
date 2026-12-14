// Once per run: build the core and the simulator, and the web UI that the core serves.
import { execFileSync } from 'node:child_process'
import path from 'node:path'
import { repo, vite } from './testbed'

export default function globalSetup() {
  execFileSync('cargo', ['build', '--quiet', '--package', 'wrenway-core', '--package', 'wrenway-simulator'], {
    cwd: repo,
    stdio: 'inherit',
  })
  // Into web/dist, where the core finds it: the same files an image ships.
  // `cargo xtask test --full` builds it in the `web` suite right before `e2e`.
  if (process.env.WRENWAY_E2E_UI_BUILT !== '1') {
    execFileSync(process.execPath, [vite, 'build', '--logLevel', 'warn'], {
      cwd: path.join(repo, 'web'),
      stdio: 'inherit',
    })
  }
}
