// The period the figures are of, between a step to the one before it and one to the one after it.

/** `name`: the period's, while there is one to show. A step that leads nowhere is grey. */
export function PeriodSteps({ name, earlier, later }: { name?: string; earlier?: () => void; later?: () => void }) {
  return (
    <div className="flex items-center gap-1">
      <Step label="Earlier" to={earlier}>‹</Step>
      <h3 className="min-w-[9.5rem] text-center font-semibold" aria-live="polite">{name ?? '\u00a0'}</h3>
      <Step label="Later" to={later}>›</Step>
    </div>
  )
}

function Step({ label, to, children }: { label: string; to?: () => void; children: string }) {
  return (
    <button type="button" aria-label={label} disabled={!to} onClick={to} className="flex size-10 items-center justify-center rounded-lg text-2xl text-slate-600 active:bg-slate-100 disabled:text-slate-300">
      {children}
    </button>
  )
}
