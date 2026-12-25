// What filters the internet of an access group's devices, on the group's sheet (#383): a row for each plugin
// that does, by its name, with what of it doesn't hold yet under that. A tap opens the plugin's sheet over
// this one. Nothing while none does.
import { useLive } from '../api/live'
import type { Group, Plugin } from '../api/client'
import { useOpenSheet } from '../ui/sheets'
import { PluginSheet } from './PluginSheet'
import { filtersOf, type Line } from './stage'
import { StatusText } from './StatusText'

export function GroupFilters({ group }: { group: Group }) {
  const plugins = useLive('plugins') ?? []
  return filtersOf(plugins, group.id).map(({ plugin, trouble }) => <FilterRow key={plugin.id} plugin={plugin} trouble={trouble} />)
}

function FilterRow({ plugin, trouble }: { plugin: Plugin; trouble: Line | null }) {
  const openSheet = useOpenSheet()
  return (
    <button type="button" onClick={() => openSheet((sheet) => <PluginSheet id={plugin.id} {...sheet} />)} className="mt-4 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 py-2 text-left shadow-sm active:bg-slate-50">
      <span className="min-w-0 flex-1">
        <span className="block font-semibold break-words">{plugin.status.name}</span>
        {trouble && <span className="block text-sm"><StatusText line={trouble} /></span>}
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
