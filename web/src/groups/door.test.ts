import { expect, test } from 'vitest'
import { countdown, takesNewDevices } from './door'

test('a countdown reads as minutes and seconds', () => {
  expect([300, 247, 60, 9, 0].map(countdown)).toEqual(['5:00', '4:07', '1:00', '0:09', '0:00'])
})

test('a code goes with every group a new device is put in, not Untrusted nor the Black hole', () => {
  expect(['home', 'visitors', 'own-1', 'untrusted', 'black_hole'].filter(takesNewDevices)).toEqual(['home', 'visitors', 'own-1'])
})
