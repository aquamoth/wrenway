// Once per run: build the core and the simulator, and the web UI that the core serves.
import { execFileSync } from 'node:child_process'
import path from 'node:path'
import { repo } from './testbed'

export default function globalSetup() {
  execFileSync('cargo', ['build', '--quiet', '--package', 'wrenway-core', '--package', 'wrenway-simulator'], {
    cwd: repo,
    stdio: 'inherit',
  })
  // Into web/dist, where the core finds it: the same files an image ships.
  execFileSync(path.join(repo, 'web/node_modules/.bin/vite'), ['build', '--logLevel', 'warn'], {
    cwd: path.join(repo, 'web'),
    stdio: 'inherit',
  })
}
