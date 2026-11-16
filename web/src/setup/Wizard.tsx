// The first-boot wizard (docs/design/first-boot.md), grown from the wizard on
// prototype/first-boot-journey and following docs/design/interaction.md. Each step is a folder
// under setup/ and an entry in STEPS.
//
// So far there is one step, so there is nothing to go back or forward to and no Next to offer:
// the progress bars, Back, Forward and the action bar join with the second step (the admin
// password). The wizard's place will come from the `setup` resource, which arrives with it too.
import type { ComponentType } from 'react'
import { CheckStep } from './check/CheckStep'

type Step = { id: string; title: string; Step: ComponentType }

const STEPS: Step[] = [{ id: 'check', title: 'Checking your router', Step: CheckStep }]

export function Wizard() {
  const { title, Step } = STEPS[0]
  return (
    <div className="pt-safe">
      <div className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        <h1 className="mt-8 text-center text-3xl font-bold">{title}</h1>
        <div className="mt-8 flex-1 pb-8">
          <Step />
        </div>
      </div>
    </div>
  )
}
