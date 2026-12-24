// The steps that set a plugin up, as the plugin tells them (docs/design/plugins.md: Steps): a tick for each
// one done, a number for each to do, and how the next one is done. The next one's button is the sheet's main
// one, at its foot. A step's own link is where the owner sees that it works, and says where it leads.
import type { Schemas } from '../api/client'
import { cx } from '../ui/cx'
import { Section } from '../ui/Section'

export function PluginSteps({ steps }: { steps: Schemas['PluginStep'][] }) {
  if (steps.length === 0) return null
  const next = steps.findIndex((s) => !s.done)
  return (
    <Section title="Set up">
      <ol className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 shadow-sm">
        {steps.map(({ text, done, how, link }, i) => (
          <li key={i} aria-current={i === next ? 'step' : undefined} className="flex gap-3 py-2">
            <span className={cx('w-5 shrink-0 text-center font-semibold', done ? 'text-emerald-600' : i === next ? 'text-orange-700' : 'text-slate-400')}>
              {done ? <span role="img" aria-label="Done">✓</span> : i + 1}
            </span>
            <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
              <div className={cx(i === next ? 'font-semibold' : !done && 'text-slate-500')}>{text}</div>
              {i === next && how.map((line, n) => <p key={n} className="mt-1 text-sm text-slate-700">{line}</p>)}
              {link && (
                <a href={link.url} target="_blank" rel="noopener noreferrer" className="inline-block py-1 text-sm font-semibold text-blue-600">
                  {`${link.label} · ${link.host}`}
                </a>
              )}
            </div>
          </li>
        ))}
      </ol>
    </Section>
  )
}
