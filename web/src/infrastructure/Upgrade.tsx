// The firmware of an adopted switch or access point (#416), at the foot of its sheet: "Upgrade to
// 25.12.7" while its maker has a newer version the router can install, under what it takes; and in the
// button's place, while it is upgraded, a ring of how far it is, as an adoption has. What newer version
// there is, the router looks up as the sheet opens (`useNewerFirmware`). One it can't install is only
// told of, among the details.
import { useEffect } from 'react'
import { api, type Infrastructure } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { JobRing } from './Adopt'
import { installable } from './details'

/** Has the router look up newer firmware for the adopted item `id` as its sheet opens; the item tells what it found. */
export function useNewerFirmware(id: string, adopted: boolean) {
  useEffect(() => {
    if (adopted) void api.POST('/api/v1/infrastructure/{id}/firmware/check', { params: { path: { id } } }).catch(() => {})
  }, [id, adopted])
}

export function Upgrade({ item }: { item: Infrastructure }) {
  const { hint, pending, send } = useSend()
  const upgrade = item.status.adoption?.upgrade
  if (upgrade?.upgrading) return <JobRing label="Upgrading" job={upgrade.job} />
  const version = installable(item)
  if (!version) return null
  const start = () => write(api.POST('/api/v1/infrastructure/{id}/upgrade', { params: { path: { id: item.id } }, body: { version } }))
  return (
    <div className="space-y-3 text-sm">
      <p className="text-center text-slate-600">What is connected to it is offline for a few minutes.</p>
      <button
        type="button"
        {...blocked(hint)}
        aria-busy={pending === 'upgrade' || undefined}
        onClick={(e) => {
          e.currentTarget.blur()
          if (!hint) send('upgrade', start)
        }}
        className={cx('min-h-14 w-full rounded-2xl px-2 text-lg font-bold', hint ? 'cursor-not-allowed bg-slate-200 text-slate-500' : 'bg-blue-600 text-white active:bg-blue-700')}
      >
        Upgrade to {version}
        {pending === 'upgrade' && <Spinner className="ml-2" />}
      </button>
    </div>
  )
}
