// The plugins, in a bottom sheet the Settings tab opens (docs/design/plugins.md): the installed ones
// first, then those on offer, each opening its own sheet over this one.
//
// The router asks for the list of what is on offer when this opens, whenever the page has the router back,
// which may have restarted without it, and again every few seconds while it can't have it: a router without
// plugins never asks by itself. What it already knows shows meanwhile.
import { useEffect, useState } from 'react'
import { api, type Plugin } from '../api/client'
import { useLive, useReachable } from '../api/live'
import { SILENT, write } from '../api/write'
import { BottomSheet } from '../ui/BottomSheet'
import { Section } from '../ui/Section'
import type { SheetProps } from '../ui/sheets'
import { PluginRow } from './PluginRow'
import { isWithoutList, noOffers, PLUGIN_ICON, sections } from './stage'
import { StatusText } from './StatusText'

/** How often the list is asked for again while it can't be had, in milliseconds. */
const ASK_AGAIN = 10_000

const check = () => void write(api.POST('/api/v1/plugins/check'), SILENT)

/** Has the router fetch the list, and says how that goes: why it couldn't be had stands while it is tried again. */
function useOffers() {
  const offers = useLive('plugin_offers')?.[0]?.offers
  const reachable = useReachable()
  const [last, setLast] = useState(offers)
  if (offers !== last && (offers === 'known' || isWithoutList(offers))) setLast(offers)
  const without = isWithoutList(last)
  useEffect(() => {
    if (reachable) check()
  }, [reachable])
  useEffect(() => {
    if (!without) return
    const again = setInterval(check, ASK_AGAIN)
    return () => clearInterval(again)
  }, [without])
  return without ? last : offers
}

export function PluginsSheet({ open, onClose }: SheetProps) {
  const plugins = useLive('plugins')
  const offers = useOffers()
  const { installed, onOffer } = sections(plugins ?? [])
  const none = noOffers(offers, installed.length > 0)
  return (
    <BottomSheet open={open} onClose={onClose} label="Plugins">
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{PLUGIN_ICON}</span>
        <h2 className="text-xl font-semibold">Plugins</h2>
      </div>
      {installed.length > 0 && (
        <Section title="Installed">
          <PluginList plugins={installed} />
        </Section>
      )}
      {plugins && (onOffer.length > 0 || none) && (
        <Section title="On offer">
          {onOffer.length > 0 ? <PluginList plugins={onOffer} /> : none && <p className="px-1 text-sm"><StatusText line={none} /></p>}
        </Section>
      )}
    </BottomSheet>
  )
}

function PluginList({ plugins }: { plugins: Plugin[] }) {
  return (
    <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 shadow-sm">
      {plugins.map((p) => <PluginRow key={p.id} plugin={p} />)}
    </ul>
  )
}
