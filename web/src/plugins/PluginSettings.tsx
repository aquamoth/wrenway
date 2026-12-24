// A plugin's settings, drawn from what its version here declares (docs/design/plugins.md: Settings and the
// web UI): a switch, a text, a choice or a set of access groups, each named by its label. No code of the
// plugin's runs in the page. Each change is saved as it is made, and the plugin is sent it at once: a text
// only when the owner is done with it, since a plugin would work with a half-typed address too.
//
// The router says each setting's kind and value, so a value of another type than its kind's never comes;
// were one to, it reads as an empty one.
import { useId, type ReactNode } from 'react'
import { api, MAX_PLUGIN_TEXT, type Plugin, type PluginSetting } from '../api/client'
import { write } from '../api/write'
import { GroupChips, toggled } from '../schedules/fields'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { usePending } from '../ui/pending'
import { Section } from '../ui/Section'
import { blocked, useSend } from '../ui/send'
import { Switch } from '../ui/Switch'

type Save<T> = (value: T) => Promise<boolean>
type Props<T> = { label: string; value: T; save: Save<T> }

export function PluginSettings({ plugin }: { plugin: Plugin }) {
  const { settings } = plugin.status
  if (settings.length === 0) return null
  return (
    <Section title="Settings">
      <div className="space-y-4">
        {settings.map((s) => <Setting key={s.name} setting={s} save={(value) => change(plugin.id, s.name, value)} />)}
      </div>
    </Section>
  )
}

/** Saves one setting; resolves `false` when the appliance refused it, whose words show over the screen. */
async function change(id: string, name: string, value: unknown): Promise<boolean> {
  const { refusal } = await write(api.PATCH('/api/v1/plugins/{id}', { params: { path: { id } }, body: { spec: { settings: { [name]: value } } } }))
  return !refusal
}

function Setting({ setting: { kind, label, value, options }, save }: { setting: PluginSetting; save: Save<unknown> }) {
  const text = typeof value === 'string' ? value : ''
  switch (kind) {
    case 'switch':
      return <SwitchSetting label={label} value={value === true} save={save} />
    case 'text':
      return (
        <Named label={label}>
          <InlineField label={label} value={text} save={save} maxLength={MAX_PLUGIN_TEXT} optional whole />
        </Named>
      )
    case 'choice':
      return <ChoiceSetting label={label} value={text} options={options} save={save} />
    case 'groups':
      return <GroupsSetting label={label} value={Array.isArray(value) ? value.filter((id) => typeof id === 'string') : []} save={save} />
  }
}

/** A setting's label over its control. */
function Named({ label, id, children }: { label: string; id?: string; children: ReactNode }) {
  return (
    <div>
      <div id={id} className="px-1 pb-1 text-sm font-semibold text-slate-500">{label}</div>
      {children}
    </div>
  )
}

function SwitchSetting({ label, value, save }: Props<boolean>) {
  const { hint } = useSend()
  const [on, step] = usePending(value, save)
  return (
    <div className="flex min-h-14 items-center gap-3 rounded-xl bg-white px-3 shadow-sm">
      <span className="min-w-0 flex-1 font-medium break-words">{label}</span>
      <Switch label={label} on={on} has={value} hint={hint} onChange={(on) => step(() => on)} />
    </div>
  )
}

function ChoiceSetting({ label, value, options, save }: Props<string> & { options: PluginSetting['options'] }) {
  const { hint } = useSend()
  const [chosen, step] = usePending(value, save)
  return (
    <Named label={label}>
      <select
        aria-label={label}
        value={chosen}
        disabled={!!hint}
        {...blocked(hint)}
        onChange={(e) => {
          const next = e.target.value
          step(() => next)
        }}
        // The clear border keeps the browser's own arrow off the edge.
        className={cx('min-h-12 w-full rounded-xl border-r-12 border-transparent bg-white pl-2 text-lg font-semibold shadow-sm outline-none focus:ring-2 focus:ring-blue-500', hint && 'cursor-not-allowed text-slate-400')}
      >
        {options.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
      </select>
    </Named>
  )
}

/** Quick taps build on each other (ui/pending.ts). */
function GroupsSetting({ label, value, save }: Props<string[]>) {
  const id = useId()
  const [chosen, step] = usePending(value, save)
  return (
    <Named label={label} id={id}>
      <div role="group" aria-labelledby={id}>
        <GroupChips chosen={chosen} toggle={(group) => step((current) => toggled(current, group))} sends />
      </div>
    </Named>
  )
}
