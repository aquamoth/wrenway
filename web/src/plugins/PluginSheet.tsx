// One plugin in a bottom sheet (docs/design/plugins.md: The owner's view), laid out the same in every
// state: its name and what it does, how it is and its version, the steps that set it up where it has any, its
// settings once it is here, and at the foot its one main button, with Remove under it once it is installed.
//
// The main button is what it asks the owner for, a link such as Sign in, which opens in a new tab and says
// where it leads; or else Install, Try again for a file that couldn't be used, or Update to 1.2.0, which is
// a text button beside such a link. While the router installs or updates it, a ring of how far that is
// takes the button's place. One the router would refuse now is ruled out, with why above it.
//
// It reads the plugin live by id. One that goes from the list altogether, removed once it was no longer on
// offer, takes its sheet along.
import { useEffect, useState, type ReactNode } from 'react'
import { api, type Plugin } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { DetailList } from '../infrastructure/Details'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { ProgressRing } from '../ui/ProgressRing'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import { PluginSettings } from './PluginSettings'
import { PluginSteps } from './PluginSteps'
import { listLine, mainAction, PLUGIN_ICON, ruledOutLine, stateLine, UNDERWAY, versionLine } from './stage'
import { StatusText } from './StatusText'

export function PluginSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const plugins = useLive('plugins')
  const [removing, setRemoving] = useState(false)
  const plugin = plugins?.find((p) => p.id === id)
  const gone = !!plugins && !plugin
  useEffect(() => {
    if (gone) onClose()
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once, as it goes: `onClose` is new at every render
  }, [gone])
  // A plugin removed elsewhere, while this asks, isn't asked about again once it is installed anew.
  const installed = !!plugin?.spec.installed
  if (removing && !installed) setRemoving(false)
  if (!plugin) return null
  const { status } = plugin
  const underway = UNDERWAY[status.stage]
  const why = ruledOutLine(plugin)
  const actions = foot(plugin, () => setRemoving(true))
  return (
    <BottomSheet
      open={open}
      onClose={onClose}
      label={status.name}
      actions={actions.length ? actions : undefined}
      bar={underway && <ProgressRing label={underway} done={status.percent ?? 0} />}
    >
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{PLUGIN_ICON}</span>
        <h2 className="min-w-0 text-xl font-semibold break-words">{status.name}</h2>
      </div>
      {status.summary && <p className="mt-3 px-1 text-slate-700">{status.summary}</p>}
      <PluginDetails plugin={plugin} />
      {why && <p className="mt-4 px-1 text-sm text-slate-600">{why}</p>}
      <PluginSteps steps={status.says?.steps ?? []} />
      <PluginSettings plugin={plugin} />
      <ConfirmDialog
        open={open && removing}
        title={`Remove ${status.name}?`}
        action="Remove"
        onConfirm={async () => {
          await write(api.DELETE('/api/v1/plugins/{id}', { params: { path: { id } } }))
          setRemoving(false)
        }}
        onCancel={() => setRemoving(false)}
      >
        <p>Its data is erased.</p>
      </ConfirmDialog>
    </BottomSheet>
  )
}

/** What the sheet's action bar holds: what the plugin asks for or its next version, then Remove. */
function foot(plugin: Plugin, remove: () => void): Action[] {
  const actions: Action[] = []
  const params = { params: { path: { id: plugin.id } } }
  const link = plugin.status.says?.link
  if (link) actions.push({ label: link.label, link, primary: true })
  const main = mainAction(plugin)
  if (main) {
    const act = () => (main.kind === 'install' ? write(api.POST('/api/v1/plugins/{id}/install', params)) : write(api.POST('/api/v1/plugins/{id}/update', params)))
    actions.push({ label: main.label, primary: !link, ruledOut: plugin.status.ruled_out ?? undefined, onClick: act })
  }
  if (plugin.spec.installed) actions.push({ label: 'Remove', local: true, onClick: remove })
  return actions
}

/** How it is, its version, the list it has the router refuse, and the plugin that took its place, if one did, which opens over this one. */
function PluginDetails({ plugin }: { plugin: Plugin }) {
  const openSheet = useOpenSheet()
  const { successor } = plugin.status
  const list = listLine(plugin)
  const rows: [string, ReactNode][] = [
    ['State', <Value><StatusText line={stateLine(plugin)} /></Value>],
    ['Version', <Value><StatusText line={versionLine(plugin)} /></Value>],
  ]
  if (list) rows.push(['List', <Value>{list}</Value>])
  if (successor) {
    rows.push([
      'Replaced by',
      <button type="button" onClick={() => openSheet((sheet) => <PluginSheet id={successor.id} {...sheet} />)} className="text-blue-600">
        {successor.name}
      </button>,
    ])
  }
  return <DetailList rows={rows} />
}

/** A value shown whole, over several lines when it is long: a plugin may say as much as 100 characters. */
function Value({ children }: { children: ReactNode }) {
  return <span className="block text-right whitespace-normal [overflow-wrap:anywhere]">{children}</span>
}
