// What the pages say of a plugin, from what the router says of it (docs/design/plugins.md: The owner's
// view): one line each for its state, its version and its row in the list, and the one main action.
// Plain logic, no drawing: a new stage in the API fails the build here until it has words.
import type { Plugin, Schemas } from '../api/client'

/** Every plugin's icon, and that of the list. */
export const PLUGIN_ICON = '🧩'

/** `busy`: the router is at it. `attention` (orange) is the owner's to look at, `bad` (red) doesn't work. */
export type Tone = 'plain' | 'good' | 'busy' | 'attention' | 'bad'
export type Line = { tone: Tone; text: string }

const HEALTH: Record<Schemas['PluginHealth'], Tone> = { well: 'good', attention: 'attention', problem: 'bad' }

const NEEDS_NEWER_WRENWAY: Line = { tone: 'attention', text: 'Needs a newer Wrenway' }
const DISK_FULL: Line = { tone: 'bad', text: 'The disk is full' }

/** What it waits for, in place of its stage; nothing for the box itself, which is only starting. */
const WAITS: Record<Schemas['PluginWait'], Line | null> = {
  internet: { tone: 'attention', text: 'Waiting to be fetched' },
  room: DISK_FULL,
  wrenway_trial: { tone: 'busy', text: "Waiting for Wrenway's trial to end" },
  hardware: null,
}

/** What of a plugin's filter doesn't hold yet, by the router's word, which wins over the plugin's: it can't know. */
const FILTERS: Record<Schemas['PluginFilterStage'], Line | null> = {
  off: null,
  fetching: { tone: 'busy', text: 'Fetching the list…' },
  not_fetched: { tone: 'attention', text: "The list couldn't be fetched" },
  not_taken: { tone: 'bad', text: "The list couldn't be used" },
  taking_effect: { tone: 'busy', text: 'Taking effect…' },
  on: null,
}

/** How it is: the value of its State row, the same place in every state. */
export function stateLine({ status }: Plugin): Line {
  const waits = status.waits_for && WAITS[status.waits_for]
  if (waits) return waits
  const filter = status.stage === 'running' && status.filter && FILTERS[status.filter.stage]
  if (filter) return filter
  switch (status.stage) {
    case 'on_offer':
      return { tone: 'plain', text: 'Not installed' }
    case 'installing':
      return { tone: 'busy', text: 'Installing…' }
    case 'updating':
      return { tone: 'busy', text: `Updating to ${status.to}…` }
    case 'starting':
    case 'waiting':
      return { tone: 'busy', text: 'Starting…' }
    case 'running':
      return { tone: status.says ? HEALTH[status.says.health] : 'good', text: status.says?.text || 'Running' }
    case 'not_working':
      return { tone: 'bad', text: 'Not working' }
    case 'withdrawn':
      return { tone: 'bad', text: 'No longer available' }
    case 'other_hardware':
      return { tone: 'bad', text: 'Not for this router' }
    case 'needs_newer_wrenway':
      return NEEDS_NEWER_WRENWAY
    case 'needs_memory':
      return { tone: 'attention', text: status.ruled_out ?? 'Needs more memory.' }
    case 'refused':
      return { tone: 'bad', text: "The file couldn't be used" }
    case 'disk_full':
      return DISK_FULL
  }
}

/** Why an update ended before its version ever ran. */
const UNDONE: Record<Schemas['PluginUndoneWhy'], (version: string) => string> = {
  not_fetched: (version) => `${version} couldn't be fetched.`,
  no_room: (version) => `There was no room for ${version}.`,
  not_usable: (version) => `${version} couldn't be used.`,
}

/** The makers took back the version here: the update, once there is one, is the way off it. */
const withdrawn = (version: string): Line => ({ tone: 'attention', text: `${version} was withdrawn` })

/** The version here, and what is wrong with it, or the one that installing it brings: the value of its Version row. */
export function versionLine({ status }: Plugin): Line {
  const { version, failed, undone } = status
  if (!version) return { tone: 'plain', text: status.to ?? '—' }
  if (status.withdrawn) return { tone: 'attention', text: `${version}, no longer updated` }
  if (undone && status.stage === 'running') return { tone: 'attention', text: `${UNDONE[undone.why](undone.version)} ${version} runs.` }
  if (failed && status.stage === 'running') return { tone: 'attention', text: `${failed} didn't work. ${version} runs.` }
  if (status.version_withdrawn) return withdrawn(version)
  return { tone: 'plain', text: version }
}

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' })
const COUNT = new Intl.NumberFormat()

/** What its filter refuses, and of when that is, whether the plugin runs or not: the value of its List row. */
export function listLine({ status }: Plugin): string | null {
  const { filter } = status
  if (filter?.stage !== 'on' || !filter.fetched) return null
  return `${COUNT.format(filter.names)} sites, ${WHEN.format(new Date(filter.fetched))}`
}

/** Those that filter what the devices of access group `group` reach, each with what of it doesn't hold yet. */
export function filtersOf(plugins: Plugin[], group: string): { plugin: Plugin; trouble: Line | null }[] {
  return sections(plugins)
    .installed.filter(({ status }) => status.filter?.groups.includes(group))
    .map((plugin) => ({ plugin, trouble: plugin.status.filter && FILTERS[plugin.status.filter.stage] }))
}

/**
 * Its status line in the list: how it is; of one that is well, whether it is no longer updated, its version
 * was withdrawn, it has an update or its last one didn't work; and of one that isn't installed, why it can't
 * be, or what it does.
 */
export function rowLine(plugin: Plugin): Line {
  const { status } = plugin
  if (status.stage === 'on_offer') return status.ruled_out ? { tone: 'attention', text: status.ruled_out } : { tone: 'plain', text: status.summary }
  const state = stateLine(plugin)
  if (state.tone === 'busy' && status.percent !== null) return { ...state, text: `${UNDERWAY[status.stage] ?? state.text} ${status.percent}%` }
  if (state.tone !== 'good') return state
  if (status.withdrawn) return { tone: 'attention', text: 'No longer updated' }
  if (status.version_withdrawn && status.version) return withdrawn(status.version)
  if (status.update) return { tone: 'plain', text: 'Update available' }
  if (status.failed) return { tone: 'plain', text: `${status.failed} didn't work` }
  return state
}

/** What the ring at the foot of its sheet is of, while the router installs or updates it. */
export const UNDERWAY: Partial<Record<Schemas['PluginStage'], string>> = { installing: 'Installing', updating: 'Updating' }

export type Main = { kind: 'install' | 'update'; label: string }

/** What its sheet's main button does, if it has one. */
export function mainAction({ spec, status }: Plugin): Main | null {
  if (!spec.installed) return status.stage === 'on_offer' ? { kind: 'install', label: 'Install' } : null
  if (status.stage === 'refused') return { kind: 'install', label: 'Try again' }
  return status.update ? { kind: 'update', label: `Update to ${status.update}` } : null
}

/** Why its main button is ruled out, for a phone, which has no tooltip; nothing when its state says so already. */
export function ruledOutLine({ status }: Plugin): string | null {
  return status.stage === 'disk_full' || status.stage === 'needs_memory' ? null : status.ruled_out
}

/** The installed ones and those on offer, each by name: a live change reaches the page in no order. */
export function sections(plugins: Plugin[]): { installed: Plugin[]; onOffer: Plugin[] } {
  const byName = [...plugins].sort((a, b) => a.status.name.localeCompare(b.status.name) || a.id.localeCompare(b.id))
  return { installed: byName.filter((p) => p.spec.installed), onOffer: byName.filter((p) => !p.spec.installed) }
}

/** Why the router doesn't have the list; of the others, it has it or is on its way to it. */
const NO_LIST: Partial<Record<Schemas['Offers'], Line>> = {
  unreachable: { tone: 'attention', text: "The list couldn't be fetched" },
  unusable: { tone: 'attention', text: "The list couldn't be used" },
  needs_newer_wrenway: NEEDS_NEWER_WRENWAY,
}

/** Whether the router tried to get the list, and doesn't have it. */
export const isWithoutList = (offers: Schemas['Offers'] | undefined): boolean => offers !== undefined && offers in NO_LIST

/**
 * The line in place of the ones on offer, while there are none. Beside installed ones only a list that
 * can't be had has one: they may be all there is, and a line that comes and goes would move them.
 */
export function noOffers(offers: Schemas['Offers'] | undefined, anyInstalled: boolean): Line | null {
  const trouble = offers && NO_LIST[offers]
  if (trouble) return trouble
  if (anyInstalled) return null
  return offers === 'known' ? { tone: 'plain', text: 'No plugins on offer.' } : { tone: 'busy', text: 'Fetching the list…' }
}
