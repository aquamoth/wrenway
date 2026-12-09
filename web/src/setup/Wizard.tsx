// The first-boot wizard (docs/design/first-boot.md), grown from the wizard on
// prototype/first-boot-journey and following docs/design/interaction.md.
//
// The wizard's place is the `setup` resource's `spec.step`, kept by the appliance: every move
// (Next, Back, Forward) is saved there first, so the wizard resumes at the same step after a
// reload or a restart of the core, and on any signed-in browser.
//
// Activate, on the last step, ends the wizard for good: from then on the appliance refuses to move
// it, and the app shows the daily view instead. A browser still on the wizard when another one
// activates leaves it at its next move.
//
// **Adding a step:** a folder under setup/ with its page, and an entry in STEPS in the wizard's
// order, with the same id as its variant of `Step` in the core (crates/core/src/state/setup.rs).
// The build fails while a step the core knows has no page here. A page gets `StepProps` and puts
// its buttons in the action bar with `<StepActions>` (step.tsx); its Next calls `next()` once the
// step's work is saved. It opens a bottom sheet with `useOpenSheet()` (ui/sheets.tsx), as the daily
// view does: each step holds its own, so its sheets go with it.
// A step whose page draws something that fills the screen (the Your network step's map, #175) says
// `fills`: its page then takes all the height the heading and the action bar leave, and no more.
//
// **Which steps the wizard has** is the appliance's to say (`setup.status.steps`): the Wi-Fi step
// only once there is Wi-Fi to configure, which trusting an access point on the step before brings. The
// wizard follows `setup` live for it, so the step (and its bar in the progress) appears as soon as
// the access point is trusted. A step that has appeared never goes again, so the wizard has every
// step either the page's copy of `setup` or the live one lists.
import { useState, type ComponentType } from 'react'
import { api, type Setup, type Step } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { SheetHost } from '../ui/sheets'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { CheckStep } from './check/CheckStep'
import { DevicesStep } from './devices/DevicesStep'
import { PasswordStep } from './password/PasswordStep'
import { ReadyStep } from './ready/ReadyStep'
import { ScanStep } from './scan/ScanStep'
import { ActionSlot, type StepProps } from './step'
import { WelcomeStep } from './welcome/WelcomeStep'
import { WifiStep } from './wifi/WifiStep'

/** `fills`: the page fills the screen between the heading and the action bar, and doesn't scroll, as the network map does. */
type StepPage = { id: Step; title: string; Page: ComponentType<StepProps>; fills?: boolean }

const STEPS = [
  { id: 'welcome', title: 'Welcome to Wrenway', Page: WelcomeStep },
  { id: 'check', title: 'Checking your router', Page: CheckStep },
  { id: 'password', title: 'Admin password', Page: PasswordStep },
  { id: 'scan', title: 'Your network', Page: ScanStep, fills: true },
  { id: 'wifi', title: 'Your Wi-Fi', Page: WifiStep },
  { id: 'devices', title: 'Your devices', Page: DevicesStep },
  { id: 'ready', title: 'Ready', Page: ReadyStep },
] as const satisfies readonly StepPage[]

// Every step the core knows has a page: this line fails the build when one is missing from STEPS.
const everyStep: Exclude<Step, (typeof STEPS)[number]['id']> extends never ? true : never = true
void everyStep

export function Wizard({ setup, onChange }: { setup: Setup; onChange: (setup: Setup) => void }) {
  const live = useLive('setup')?.[0]
  const has = new Set<Step>([...setup.status.steps, ...(live?.status.steps ?? [])])
  const steps = STEPS.filter((s) => has.has(s.id))
  const at = Math.max(0, steps.findIndex((s) => s.id === setup.spec.step))
  const furthest = steps.findIndex((s) => s.id === setup.status.furthest_step)
  const [direction, setDirection] = useState<'next' | 'back'>('next')
  const [bar, setBar] = useState<HTMLDivElement | null>(null)
  const { title, Page } = steps[at]
  const fills = 'fills' in steps[at] && steps[at].fills

  const refresh = async () => {
    const { data } = await api.GET('/api/v1/setup')
    if (data) onChange(data)
  }

  const go = async (to: number) => {
    // Activated from another browser meanwhile: the wizard is gone, so leave it, with no word. A move
    // refused, or that didn't get through in time, stays where it is, and says so; nothing that comes
    // later moves the page (api/client.ts).
    const { data, refusal } = await write(api.PATCH('/api/v1/setup', { body: { spec: { step: steps[to].id } } }), { report: (refusal) => refusal.code !== 'activated' })
    if (refusal?.code === 'activated') await refresh()
    if (!data) return false
    setDirection(to < at ? 'back' : 'next')
    onChange(data)
    scrollTo(0, 0)
    return true
  }

  return (
    <div className="pt-safe">
      <div className={cx('mx-auto flex w-full max-w-md flex-col overflow-x-clip px-5 pt-6', fills ? 'h-dvh' : 'min-h-dvh')}>
        <div className="flex h-9 items-center">
          <div className="w-24">{at > 0 && <NavButton label="Back" text="‹ Back" onClick={() => go(at - 1)} />}</div>
          <div className="flex flex-1 justify-center gap-1.5" aria-hidden="true">
            {steps.map((s, i) => <span key={s.id} className={cx('h-1.5 w-6 rounded-full', i <= at ? 'bg-blue-600' : 'bg-slate-200')} />)}
          </div>
          <div className="w-24 text-right">{at < furthest && <NavButton label="Forward" text="Forward ›" onClick={() => go(at + 1)} />}</div>
        </div>
        {/* Keyed by step, so each page slides in from the side it comes from; the action bar stays put. */}
        <div key={steps[at].id} className={cx('flex min-h-0 flex-1 flex-col', direction === 'next' ? 'animate-page-next' : 'animate-page-back')}>
          <h1 className="mt-8 text-center text-3xl font-bold">{title}</h1>
          <div className={cx('mt-8 flex-1', fills ? 'flex min-h-0 flex-col pb-2' : 'pb-8')}>
            <ActionSlot.Provider value={bar}>
              <SheetHost>
                <Page setup={setup} next={() => go(Math.min(at + 1, steps.length - 1))} refresh={refresh} />
              </SheetHost>
            </ActionSlot.Provider>
          </div>
        </div>
        <div ref={setBar} className="pb-safe sticky bottom-0 -mx-5 bg-slate-100/95 px-5 pt-3 pb-5 backdrop-blur empty:hidden" />
      </div>
    </div>
  )
}

/**
 * Back or Forward. Each move is saved with the appliance first, so it sends a request (ui/send.ts):
 * grayed out while the page can't reach the router, and a spinner beside it until the move is answered.
 */
function NavButton({ label, text, onClick }: { label: string; text: string; onClick: () => Promise<unknown> }) {
  const { hint, pending, send } = useSend()
  return (
    <button
      type="button"
      aria-label={label}
      {...blocked(hint)}
      aria-busy={pending ? true : undefined}
      onClick={() => send(label, onClick)}
      className={cx('relative text-sm font-semibold text-blue-600', hint && 'cursor-not-allowed opacity-40')}
    >
      {text}
      {/* Beside it, toward the middle and out of the flow, so the row doesn't move. */}
      {pending && <Spinner className={cx('absolute top-1/2 mx-1.5 -translate-y-1/2', label === 'Back' ? 'left-full' : 'right-full')} />}
    </button>
  )
}
