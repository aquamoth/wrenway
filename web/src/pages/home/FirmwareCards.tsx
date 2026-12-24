// The Home tab's cards for the router's own version (docs/design/upgrades.md, #315), first on the
// tab, while there is something to say or do, as the Settings tab says it too:
//
// - **"1.2.0 didn't pass its trial"**, red, once a version the owner upgraded to fell back: the
//   router went back to the version before. OK takes it away on this browser, for that version.
// - **"1.2.0 is on trial"**, amber, while the version running is: it opens Go back.
// - **"Upgrade to 1.2.0"**, one per upgrade file on a USB stick that the router takes: it opens the
//   upgrade's sheet.
//
// A new release isn't here: the Settings tab offers it.
//
// The router doesn't say when a stick comes or goes, so the tab asks every few seconds
// (system/firmware.ts).
import { useState } from 'react'
import { useFirmware } from '../../system/firmware'
import { useOpenSheet } from '../../ui/sheets'
import { GoBackSheet, ICON, UpgradeSheet } from '../settings/SettingsSheets'
import { Card } from './Card'

/** Where this browser keeps the failed version whose card the owner took away. */
const SEEN = 'wrenway.failed-trial-seen'

function seen(): string | null {
  try {
    return localStorage.getItem(SEEN)
  } catch {
    return null
  }
}

export function FirmwareCards() {
  const { firmware } = useFirmware()
  const openSheet = useOpenSheet()
  const [dismissed, setDismissed] = useState(seen)
  if (!firmware?.upgradeable) return null
  const other = firmware.other
  const failed = other?.state === 'failed' && dismissed !== other.version ? other.version : null
  const busy = !!firmware.upgrade
  const offered = busy || firmware.trial ? [] : firmware.files.filter((f) => !f.refused)
  const dismiss = (version: string) => {
    try {
      localStorage.setItem(SEEN, version)
    } catch {
      // Kept for this page only.
    }
    setDismissed(version)
  }
  return (
    <>
      {failed && (
        <div role="alert" className="mt-6 flex items-center gap-4 rounded-2xl border border-red-200 bg-red-50 p-4 shadow-sm">
          <span className="text-4xl" aria-hidden="true">⚠️</span>
          <span className="min-w-0 flex-1">
            <span className="block font-semibold text-red-800">{failed} didn't pass its trial</span>
            <span className="block text-sm text-slate-700">The router went back to {firmware.version}.</span>
          </span>
          <button type="button" onClick={() => dismiss(failed)} className="min-h-11 shrink-0 rounded-xl px-3 font-semibold text-red-800 active:bg-red-100">
            OK
          </button>
        </div>
      )}
      {firmware.trial && other && (
        <Card className="mt-6" attention onClick={() => openSheet((sheet) => <GoBackSheet version={other.version} trial {...sheet} />)}>
          <span className="text-4xl" aria-hidden="true">{ICON.version}</span>
          <span className="min-w-0 flex-1">
            <span className="block font-semibold">{firmware.version} is on trial</span>
            <span className="block text-sm text-slate-600">Go back to {other.version}</span>
          </span>
        </Card>
      )}
      {offered.map((f) => (
        <Card key={f.id} className="mt-6" onClick={() => openSheet((sheet) => <UpgradeSheet file={f.id} version={f.version} {...sheet} />)}>
          <span className="text-4xl" aria-hidden="true">{ICON.upgrade}</span>
          <span className="min-w-0 flex-1">
            <span className="block font-semibold">Upgrade to {f.version}</span>
            <span className="block truncate text-sm text-slate-600">{f.name}</span>
          </span>
        </Card>
      ))}
    </>
  )
}
