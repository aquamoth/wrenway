// The disk an install erases (docs/design/first-boot.md: Install on this box), wherever it is offered:
// the Settings tab's install sheet and the stick's first page. One disk is named in a sentence, "Erases
// <disk> and installs Wrenway on it.", and needs no choice; several are a list to pick one from. Each
// is named as printed on it, two alike told apart by their slot. Its technical line (device path, bus
// position, serial) is its tooltip on hover, and shows under its name on a long press, for a
// technical owner who checks which disk it is; another long press hides it.
import { useRef, useState, type ReactNode } from 'react'
import type { InstallDisk } from './install'

/** How long a press lasts before it counts as a long press, in milliseconds. */
const LONG_PRESS = 500

export function DiskChoice({ upgrading, disks, chosen, onChoose }: {
  upgrading?: boolean
  disks: InstallDisk[]
  /** The id of the disk picked from several. */
  chosen: string | null
  onChoose: (id: string) => void
}) {
  if (disks.length === 1) {
    return (
      <Technical disk={disks[0]}>
        <p className="font-semibold" title={disks[0].technical}>
          {upgrading ? `Upgrade Wrenway on ${disks[0].name}.` : `Erases ${disks[0].name} and installs Wrenway on it.`}
        </p>
      </Technical>
    )
  }
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-2 font-semibold">{upgrading ? 'Which installation to upgrade' : 'Which disk to erase and install Wrenway on'}</legend>
      {disks.map((d) => (
        <Technical key={d.id} disk={d}>
          <label title={d.technical} className="flex min-h-11 items-center gap-3 rounded-xl bg-white px-3 shadow-sm">
            <input type="radio" name="disk" value={d.id} checked={chosen === d.id} onChange={() => onChoose(d.id)} />
            {d.name}
          </label>
        </Technical>
      ))}
    </fieldset>
  )
}

/** `children`, naming `disk`, with its technical line under them once pressed long. */
function Technical({ disk, children }: { disk: InstallDisk; children: ReactNode }) {
  const [shown, setShown] = useState(false)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const release = () => clearTimeout(timer.current)
  return (
    <div
      className="select-none [-webkit-touch-callout:none]"
      onPointerDown={() => {
        release()
        timer.current = setTimeout(() => setShown((s) => !s), LONG_PRESS)
      }}
      onPointerUp={release}
      onPointerLeave={release}
      onPointerCancel={release}
      // A long press opens no menu of the browser's own.
      onContextMenu={(e) => e.preventDefault()}
    >
      {children}
      {shown && <p className="mt-1 px-3 text-sm break-all text-slate-500">{disk.technical}</p>}
    </div>
  )
}
