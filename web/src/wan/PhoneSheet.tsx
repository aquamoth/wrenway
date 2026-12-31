// A phone on the router's USB in a bottom sheet, opened from the map (#507): whether the home's
// internet goes over it, it waits or it doesn't share its internet, what to do on it when that is a
// problem, and how much went over it.
import { useLive } from '../api/live'
import { Icon } from '../icons/Icon'
import { UsageCards } from '../traffic/UsageCards'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { Section } from '../ui/Section'
import type { SheetProps } from '../ui/sheets'
import { PHONE_ICON, phoneState } from './internet'
import { Warning } from './Warning'

export function PhoneSheet({ id, daily = false, open, onClose }: SheetProps & { id: string; daily?: boolean }) {
  const wan = useLive('wans')?.[0]
  const phone = wan?.status.mobile.find((p) => p.id === id)
  // Pulled out meanwhile.
  if (!wan || !phone) return null
  const state = phoneState(wan, phone)
  return (
    <BottomSheet open={open} onClose={onClose} label={phone.name} wide={daily}>
      <div className="flex items-center gap-3">
        <Icon name={PHONE_ICON} fallback={PHONE_ICON} size={36} className="shrink-0 text-slate-600" />
        <h2 className="truncate text-xl font-semibold">{phone.name}</h2>
      </div>
      <p className={cx('mt-2 text-sm', state.color)}>{state.text}</p>
      {state.hint && <Warning>{state.hint}</Warning>}
      {daily && (
        <Section title="Traffic">
          <UsageCards of={{ kind: 'line', id }} name={phone.name} />
        </Section>
      )}
    </BottomSheet>
  )
}
