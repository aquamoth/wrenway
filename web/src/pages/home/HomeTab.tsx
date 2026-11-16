// The Home tab, grown from variant A of prototype/daily-phone-ui: a card for the devices (how many,
// and how many are on the network now), a card for the devices in Untrusted while there are any, and
// tiles for daily jobs. Every card is live. Each card is a component of its own, in the order the tab
// shows them; a card or tile for something new goes in the same way.
import type { ReactNode } from 'react'
import type { Device } from '../../api/client'
import { useLive } from '../../api/live'
import { useOpenSheet } from '../../daily/sheets'
import type { TabProps } from '../../daily/tab'
import { GroupSheet } from '../../groups/GroupSheet'
import { lookOf } from '../../groups/look'
import { cx } from '../../ui/cx'

export function HomeTab({ go }: TabProps) {
  const devices = useLive('devices')
  return (
    <div>
      <h1 className="mt-10 text-center text-3xl font-bold">Home</h1>
      {devices && <DevicesCard devices={devices} go={go} />}
      {devices && <UntrustedCard devices={devices} />}
      <div className="mt-6 grid grid-cols-2 gap-3">
        <Tile icon="👪" label="Family Wi-Fi" onClick={() => go('family')} />
      </div>
    </div>
  )
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

function DevicesCard({ devices, go }: { devices: Device[]; go: TabProps['go'] }) {
  const online = devices.filter((d) => d.status.online).length
  return (
    <Card className="mt-6" onClick={() => go('devices')}>
      <span className="text-4xl" aria-hidden="true">📱</span>
      <span className="flex-1">
        <span className="block font-semibold">{plural(devices.length, 'device')}</span>
        <span className="block text-sm text-slate-500">{online} online</span>
      </span>
    </Card>
  )
}

/** The devices in Untrusted, by name, while there are any. It opens Untrusted. */
function UntrustedCard({ devices }: { devices: Device[] }) {
  const openSheet = useOpenSheet()
  const untrusted = devices.filter((d) => d.spec.group === 'untrusted')
  if (untrusted.length === 0) return null
  return (
    <Card className="mt-3" attention onClick={() => openSheet((sheet) => <GroupSheet id="untrusted" {...sheet} />)}>
      <span className="text-4xl" aria-hidden="true">{lookOf('untrusted').icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">{plural(untrusted.length, 'untrusted device')}</span>
        <span className="block truncate text-sm text-slate-600">{untrusted.map((d) => d.spec.name).join(', ')}</span>
      </span>
    </Card>
  )
}

/** A card that opens something: a row of its contents, and a chevron. Amber when it needs attention. */
function Card({ className, attention = false, onClick, children }: { className?: string; attention?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" onClick={onClick} className={cx('flex w-full items-center gap-4 rounded-2xl p-4 text-left shadow-sm', attention ? 'border border-amber-200 bg-amber-50 active:bg-amber-100' : 'bg-white active:bg-slate-50', className)}>
      {children}
      <span className="text-slate-400" aria-hidden="true">›</span>
    </button>
  )
}

function Tile({ icon, label, onClick }: { icon: string; label: string; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="flex aspect-[4/3] flex-col items-center justify-center gap-1 rounded-2xl bg-white shadow-sm active:bg-slate-50">
      <span className="text-3xl" aria-hidden="true">{icon}</span>
      <span className="text-sm font-semibold">{label}</span>
    </button>
  )
}
