// The last step: what was set before Activate. Activate itself, the one-time button, comes with
// its own slice; until then this page has nothing to press. Each line shows only what this build
// sets.
import type { StepProps } from '../step'

export function ReadyStep({ setup }: StepProps) {
  return (
    <ul className="divide-y divide-slate-200">
      <Line done={setup.status.password_saved}>Admin password</Line>
    </ul>
  )
}

function Line({ done, children }: { done: boolean; children: string }) {
  return (
    <li className="flex gap-3 py-2">
      <span className={done ? 'text-emerald-600' : 'text-slate-300'} aria-hidden="true">{done ? '✓' : '–'}</span>
      <span className={done ? '' : 'text-slate-500'}>{children}</span>
    </li>
  )
}
