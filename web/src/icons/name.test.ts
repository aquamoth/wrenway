import { describe, expect, it } from 'vitest'
import { parseIcon, tabler } from './name'

describe('an icon’s name', () => {
  it('points at one of Tabler’s icons, by the same form the appliance checks', () => {
    expect(parseIcon('tabler:device-laptop')).toEqual({ pack: 'tabler', icon: 'device-laptop' })
    expect(parseIcon('tabler:device-gamepad-2')).toEqual({ pack: 'tabler', icon: 'device-gamepad-2' })
    expect(parseIcon(tabler('home'))).toEqual({ pack: 'tabler', icon: 'home' })
  })

  it('of any other form, or none, points at nothing, so the default is drawn', () => {
    for (const name of [undefined, null, '', 'device-laptop', 'tabler:', 'tabler:Home', 'tabler:a--b', 'upload:0a1b', 'material:laptop']) {
      expect(parseIcon(name), String(name)).toBeUndefined()
    }
  })
})
