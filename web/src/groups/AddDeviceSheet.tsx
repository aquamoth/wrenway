// Adding a new device to an access group (#451): a sheet with the household's Wi-Fi code, opened from the
// group's sheet. While the code shows, a new device that joins the Wi-Fi goes straight into the group
// (./door.ts), and the sheet says who came, each with Undo, which puts it in Untrusted. When time is
// up, a button that shows it again takes its place, in a card of the same height, so nothing moves.
import { api, type Device, type Group } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { DeviceIcon } from '../devices/DeviceIcon'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import { Spinner } from '../ui/Spinner'
import { WifiCode } from '../wifi/WifiCode'
import { countdown, takesNewDevices, useDoor } from './door'
import { useGroup } from './live'

/** The button that opens the sheet; none for a group no new device goes straight into, nor while there is no Wi-Fi. */
export function AddDevice({ group }: { group: Group }) {
  const openSheet = useOpenSheet()
  const { hint, send } = useSend()
  const wifi = useLive('wifi')?.[0]
  if (!wifi || !takesNewDevices(group.id)) return null
  return (
    <button
      type="button"
      {...blocked(hint)}
      onClick={() => send('add', () => openSheet((sheet) => <AddDeviceSheet id={group.id} {...sheet} />))}
      className={cx('text-sm font-semibold text-blue-600', hint && 'cursor-not-allowed opacity-40')}
    >
      + Add a device
    </button>
  )
}

function AddDeviceSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const group = useGroup(id)
  const wifi = useLive('wifi')?.[0]?.spec
  const devices = useLive('devices')
  const door = useDoor(id, open)
  const { hint, send } = useSend()
  if (!group || !wifi) return null
  const title = `Add a device to ${group.spec.name}`
  const came = door.letIn.map((id) => devices?.find((device) => device.id === id)).filter((device) => !!device)
  return (
    <BottomSheet open={open} onClose={onClose} label={title} actions={[{ label: 'Done', primary: true, leaves: true }]}>
      <h2 className="px-1 text-xl font-semibold">{title}</h2>
      <div className="mt-4 flex h-75 flex-col items-center justify-center rounded-2xl bg-white p-4 text-center shadow-sm">
        {door.state === 'closed' ? (
          <>
            <p className="font-semibold">The code is off.</p>
            <button
              type="button"
              {...blocked(hint)}
              onClick={() => send('again', door.again)}
              className={cx('min-h-12 rounded-xl px-4 font-semibold text-blue-600', hint ? 'cursor-not-allowed opacity-40' : 'active:bg-blue-50')}
            >
              Show the code again
            </button>
          </>
        ) : (
          <>
            <div className="flex h-52 items-center justify-center">
              {door.state === 'open' ? <WifiCode name={wifi.name} password={wifi.password} /> : <Spinner />}
            </div>
            <p className="mt-3 font-semibold">Scan with the new phone's camera.</p>
            <p className="mt-1 h-5 text-sm text-slate-500 tabular-nums">{door.state === 'open' && `${countdown(door.left)} left`}</p>
          </>
        )}
      </div>
      <div role="status">
        {came.length > 0 && (
          <div className="mt-3 divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
            {came.map((device) => <Came key={device.id} device={device} group={id} />)}
          </div>
        )}
      </div>
    </BottomSheet>
  )
}

/** A device that came while the code showed, and which group it is in now, with Undo while that is the code's. */
function Came({ device, group }: { device: Device; group: string }) {
  const { hint, pending, send } = useSend()
  const now = useGroup(device.spec.group)?.spec.name ?? device.spec.group
  const here = device.spec.group === group
  const undo = () => write(api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { group: 'untrusted' } } }))
  return (
    <div className="flex min-h-14 items-center gap-3 py-2">
      <span className="flex w-8 justify-center text-2xl text-slate-600" aria-hidden="true">
        <DeviceIcon icon={device.spec.icon} os={device.status.likely_os} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{device.spec.name}</span>
        <span className={cx('block truncate text-xs', here ? 'text-emerald-700' : 'text-slate-500')}>In {now}</span>
      </span>
      {here && (
        <button
          type="button"
          aria-label={`Undo ${device.spec.name}`}
          {...blocked(hint)}
          aria-busy={pending === 'undo' || undefined}
          onClick={() => send('undo', undo)}
          className={cx('min-h-11 rounded-lg px-3 font-semibold text-blue-600', hint ? 'cursor-not-allowed opacity-40' : 'active:bg-blue-50')}
        >
          Undo
          {pending === 'undo' && <Spinner className="ml-2" />}
        </button>
      )}
    </div>
  )
}
