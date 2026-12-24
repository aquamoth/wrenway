// One plugin in the list: its name, one status line (./stage.ts), and a chevron. A tap opens its sheet.
import type { Plugin } from '../api/client'
import { cx } from '../ui/cx'
import { useOpenSheet } from '../ui/sheets'
import { PluginSheet } from './PluginSheet'
import { rowLine } from './stage'
import { COLOUR } from './StatusText'

export function PluginRow({ plugin }: { plugin: Plugin }) {
  const openSheet = useOpenSheet()
  const { tone, text } = rowLine(plugin)
  return (
    <li>
      <button
        type="button"
        onClick={(e) => {
          e.currentTarget.blur()
          openSheet((sheet) => <PluginSheet id={plugin.id} {...sheet} />)
        }}
        className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50"
      >
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium">{plugin.status.name}</span>
          <span className={cx('line-clamp-2 text-sm [overflow-wrap:anywhere]', tone === 'plain' ? 'text-slate-500' : COLOUR[tone])}>{text}</span>
        </span>
        <span className="text-xl text-slate-300" aria-hidden="true">›</span>
      </button>
    </li>
  )
}
