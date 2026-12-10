// The Home tab's card for the devices in Untrusted, by name, while there are any: amber, since each
// one waits for someone to decide where it belongs: those the web UI shows, so not one offline
// (devices/shown.ts, handed in by the Home tab). It opens Untrusted.
import type { Device } from '../../api/client'
import { useOpenSheet } from '../../ui/sheets'
import { GroupSheet } from '../../groups/GroupSheet'
import { GroupIcon } from '../../groups/GroupIcon'
import { plural } from '../../ui/plural'
import { Card } from './Card'

export function UntrustedCard({ devices }: { devices: Device[] }) {
  const openSheet = useOpenSheet()
  const untrusted = devices.filter((d) => d.spec.group === 'untrusted')
  if (untrusted.length === 0) return null
  return (
    <Card className="mt-3" attention onClick={() => openSheet((sheet) => <GroupSheet id="untrusted" {...sheet} />)}>
      <span className="text-4xl text-amber-700" aria-hidden="true">
        <GroupIcon id="untrusted" />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">{plural(untrusted.length, 'untrusted device')}</span>
        <span className="block truncate text-sm text-slate-600">{untrusted.map((d) => d.spec.name).join(', ')}</span>
      </span>
    </Card>
  )
}
