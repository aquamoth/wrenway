// The scan for switches and access points, as a job of the appliance's (`POST
// /api/v1/infrastructure/scan`), followed live on the `jobs` topic. The scan step and the Devices
// step both start it; while it runs, the button that started it says so, with how far it has come.
import { api, type Job } from '../api/client'
import type { Action } from '../ui/ActionBar'
import { useLive } from '../api/live'
import { refuse } from '../ui/Refusal'

export type Scan = {
  /** The latest scan since the appliance started, if there has been one. */
  latest: Job | undefined
  running: boolean
  /** Whether the latest scan has ended, done or failed. */
  ended: boolean
  /**
   * Starts a scan; while one runs, the appliance answers that one instead. A refusal shows in the
   * appliance's words; resolves once the appliance has answered, or the request has failed.
   */
  start: () => Promise<void>
}

export function useScan(): Scan {
  const jobs = useLive('jobs')
  const scans = (jobs ?? []).filter((j) => j.status.kind === 'scan')
  const latest = scans.reduce<Job | undefined>((a, b) => (a && Number(a.id) > Number(b.id) ? a : b), undefined)
  return {
    latest,
    running: latest?.status.state === 'running',
    ended: latest !== undefined && latest.status.state !== 'running',
    start,
  }
}

async function start() {
  const { error } = await api.POST('/api/v1/infrastructure/scan')
  if (error) refuse(error.message)
}

/** The button that starts a scan, labelled `label`; while one runs it says so, and how far it has come, and can't be tapped. */
export function scanAction(scan: Scan, label: string, primary = false): Action {
  if (!scan.running || !scan.latest) return { label, primary, onClick: scan.start }
  const { done, total } = scan.latest.status.progress
  const percent = total ? Math.floor((done * 100) / total) : 0
  return { label: `Scanning… ${percent}%`, primary, disabled: true }
}
