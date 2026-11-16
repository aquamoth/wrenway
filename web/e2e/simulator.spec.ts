// The hardware simulator's command line against the real core, without the web UI.
import { expect, test } from './testbed'

test('a device reported from the command line is in Untrusted, and the simulator shows it black-holed', async ({ testbed, request }) => {
  await testbed.start()

  const lease = JSON.parse(await testbed.sim('lease', '02:00:00:00:00:0A', '--hostname', 'tv'))
  expect(lease).toEqual({ hardware_address: '02:00:00:00:00:0a', ip_address: expect.any(String), hostname: 'tv' })

  await expect.poll(async () => (await (await request.get(`${testbed.coreUrl}/api/v1/devices`)).json()).items).toEqual([
    expect.objectContaining({ spec: { name: 'tv', group: 'untrusted' } }),
  ])
  await expect.poll(async () => JSON.parse(await testbed.sim('show'))).toEqual({
    reachability: { black_hole: ['02:00:00:00:00:0a'] },
  })
})

test('the simulator refuses a hardware address that is not one', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('lease', 'not-an-address')).rejects.toThrow(/InvalidHardwareAddress/)
})

test('the core refuses a HAL of another contract version, and stops with exit code 3', async ({ testbed }) => {
  await testbed.startSimulator(['--contract-version', '999'])

  expect(await testbed.coreExitCode()).toBe(3)
})
