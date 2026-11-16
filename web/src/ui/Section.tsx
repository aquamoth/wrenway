// A section of a page or a sheet: a small title, and its content under it.
import type { ReactNode } from 'react'

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-6">
      <h2 className="mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase">{title}</h2>
      {children}
    </section>
  )
}
