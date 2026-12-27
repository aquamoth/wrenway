// The Home tab's card that asks for the internet port, amber, while the router knows none of its ports
// as that one (#488): activated or restored without it. Until the owner chooses, the router serves
// only the ports its owner is on.
import { useLive } from '../../api/live'
import { CHOOSE_PORT, portUnknown, WanPorts } from '../../wan/WanPorts'

export function InternetPortCard() {
  const wan = useLive('wans')?.[0]
  if (!wan || !portUnknown(wan)) return null
  return (
    <section aria-labelledby="internet-port" className="mt-6 rounded-2xl border border-amber-200 bg-amber-50 p-4 shadow-sm">
      <h2 id="internet-port" className="mb-3 font-semibold">{CHOOSE_PORT}</h2>
      <WanPorts wan={wan} labelledBy="internet-port" />
    </section>
  )
}
