// The two ways a switch or an access point gets set up, as two tabs on its sheet (#205):
//
// - **Adoption**: the router sets it up itself (Adoption). Greyed for a model the router can't adopt,
//   or one that isn't trusted and reached by cable (`status.adoption` is null).
// - **Set up by hand**: the owner does it on its own settings page. Not trusted yet: "Trust it first".
//   Trusted: the changes to make there (HandSetupSteps), under Open settings where the bar at the
//   sheet's foot has Trust in its place (one reached over Wi-Fi). Once a check has passed, the steps
//   are a row that opens a sheet of their own (HandSetupSheet).
//
// It opens on Adoption whenever that is possible, unless the owner set it up by hand already and the
// check passed; the owner's own pick stays while the sheet is open (useSetupTab). The bar at the
// sheet's foot (TrustBar: Trust or Open settings, and Check settings) and the item's anomalies are
// Set up by hand's alone, so the sheet shows them only there.
import { useId, useState } from 'react'
import type { Infrastructure } from '../api/client'
import { cx } from '../ui/cx'
import { useOpenSheet } from '../ui/sheets'
import { Adoption } from './Adoption'
import { HandSetupSheet, HandSetupSteps } from './HandSetupSheet'
import { waitsForTrust } from './trust'
import { OpenSettings } from './TrustBar'

const ROW = 'flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 text-left shadow-sm active:bg-slate-50'

export type Tab = 'adoption' | 'hand'

/**
 * Which tab `item`'s sheet shows, and the owner's pick: the sheet keeps the bar at its foot (Open
 * settings, Check settings) and the anomalies for Set up by hand alone, so it reads it too. `item`
 * may not be there yet: hooks come before the sheet knows.
 */
export function useSetupTab(item: Infrastructure | undefined): [Tab, (tab: Tab) => void] {
  const [picked, setPicked] = useState<Tab>()
  const adoption = item?.status.adoption
  const confirmed = !!item?.spec.trusted && item?.status.check === 'passed'
  const opens: Tab = adoption && !(adoption.state === 'needs_factory_reset' && confirmed) ? 'adoption' : 'hand'
  return [adoption ? (picked ?? opens) : 'hand', setPicked]
}

export function SetupTabs({ item, tab, onPick }: { item: Infrastructure; tab: Tab; onPick: (tab: Tab) => void }) {
  const id = useId()
  const adoption = item.status.adoption
  const trusted = !!item.spec.trusted
  const confirmed = trusted && item.status.check === 'passed'
  const tabs: [Tab, string, boolean][] = [
    ['adoption', 'Adoption', !adoption],
    ['hand', 'Set up by hand', false],
  ]

  return (
    <div className="mt-4">
      <div role="tablist" aria-label="Set up" className="grid grid-cols-2 gap-1 rounded-2xl bg-slate-200 p-1">
        {tabs.map(([key, label, disabled]) => (
          <button
            key={key}
            type="button"
            role="tab"
            id={`${id}-${key}`}
            aria-controls={`${id}-panel`}
            aria-selected={tab === key}
            disabled={disabled}
            onClick={() => onPick(key)}
            className={cx('min-h-11 rounded-xl px-2 font-medium', tab === key ? 'bg-white text-slate-900 shadow-sm' : 'text-slate-600', disabled && 'cursor-not-allowed text-slate-400')}
          >
            {label}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-${tab}`} className="mt-3">
        {tab === 'adoption' ? (
          <div className="rounded-2xl bg-white p-4 shadow-sm">
            <Adoption item={item} />
          </div>
        ) : (
          <ByHand item={item} trusted={trusted} confirmed={confirmed} />
        )}
      </div>
    </div>
  )
}

function ByHand({ item, trusted, confirmed }: { item: Infrastructure; trusted: boolean; confirmed: boolean }) {
  const openSheet = useOpenSheet()
  if (!trusted) {
    return <p className="rounded-2xl bg-white p-4 text-slate-600 shadow-sm">Trust it first: its hand-setup steps follow.</p>
  }
  if (confirmed && item.status.hand_setup) {
    return (
      <button type="button" onClick={() => openSheet((sheet) => <HandSetupSheet id={item.id} {...sheet} />)} className={ROW}>
        <span className="min-w-0 flex-1 font-medium">Hand-setup steps</span>
        <span className="text-xl text-slate-300" aria-hidden="true">›</span>
      </button>
    )
  }
  return (
    <div className="rounded-2xl bg-white p-4 shadow-sm">
      {waitsForTrust(item) && (
        <div className="mb-3 grid">
          <OpenSettings item={item} />
        </div>
      )}
      <p className="text-slate-600">On its settings page, make these changes:</p>
      <HandSetupSteps item={item} className="mt-3" />
    </div>
  )
}
