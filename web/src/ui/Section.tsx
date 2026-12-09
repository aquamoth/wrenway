// A section of a page or a sheet: a small title, and its content under it. An action that adds to the
// section (such as "+ New schedule") sits right of the title. The title names the section, so it is a
// region a screen reader can jump to.
import { useId, type ReactNode } from 'react'

export function Section({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  const id = useId()
  return (
    <section aria-labelledby={id} className="mt-6">
      <div className="mb-2 flex items-baseline justify-between gap-3 px-1">
        <h2 id={id} className="text-xs font-bold tracking-wide text-slate-500 uppercase">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  )
}
