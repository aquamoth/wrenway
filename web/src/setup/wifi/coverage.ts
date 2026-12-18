import type { Infrastructure } from '../../api/client'

const names = new Intl.ListFormat('en-GB')

/** Trust puts an AP on the Wi-Fi list. Only adoption lets Wrenway configure it. */
export function wifiInstructions(points: Infrastructure[]): string[] {
  const managed: string[] = []
  const adopting: string[] = []
  const manual: string[] = []
  for (const { spec, status } of points) {
    if (spec.kind === 'appliance' || status.adoption?.state === 'adopted') managed.push(spec.name)
    else if (status.adoption?.state === 'adopting') adopting.push(spec.name)
    else manual.push(spec.name)
  }

  const lines: string[] = []
  if (managed.length) lines.push(`When you select Activate, Wrenway will set this Wi-Fi name and password on ${names.format(managed)}.`)
  if (adopting.length) lines.push(`Wrenway is adopting ${names.format(adopting)}. Wi-Fi starts once adoption and activation are complete.`)
  if (manual.length) lines.push(`Set the same Wi-Fi name and password on ${names.format(manual)} by hand.`)
  return lines
}
