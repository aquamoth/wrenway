// Plugins from the core to the simulated box and back (docs/design/plugins.md): the core fetches the example
// plugin the simulator publishes, the simulator runs it, and the core asks it how it is over its own socket.
import { expect, test, type Testbed } from './testbed'

/** What the REST API says of the example plugin now, in short. */
async function example(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/plugins/example')
  const { stage, version, update, failed, says } = (body as { status: Record<string, unknown> }).status
  return { stage, version, update, failed, says: (says as { text: string } | null)?.text ?? null }
}

for (const transport of ['unix', 'tcp'] as const) {
  test.describe(`over ${transport}`, () => {
    test.use({ transport })
    test.skip(transport === 'unix' && process.platform === 'win32', 'Windows has no Unix sockets')

    test('a plugin is installed, updated, and outlives the core, its box and an update that never works', async ({ testbed }) => {
      await testbed.start()
      await testbed.activate()
      await testbed.request('POST', '/api/v1/plugins/check')
      expect((await testbed.request('POST', '/api/v1/plugins/example/install')).status).toBe(202)
      const installed = { stage: 'running', version: '1.0.0', update: null, failed: null, says: 'Hello. Started once.' }
      await expect.poll(() => example(testbed)).toEqual(installed)

      await testbed.sim('plugin-list', '1.1.0')
      await testbed.request('POST', '/api/v1/plugins/check')
      await testbed.request('POST', '/api/v1/plugins/example/update')
      await expect.poll(() => example(testbed)).toMatchObject({ stage: 'running', version: '1.1.0' })

      await testbed.restartCore()
      await testbed.signIn()
      await expect.poll(() => example(testbed)).toEqual({ ...installed, version: '1.1.0', says: 'Hello. Started 2 times.' })

      await testbed.sim('plugin-list', '1.2.0')
      await testbed.request('POST', '/api/v1/plugins/check')
      expect(await example(testbed)).toMatchObject({ update: '1.2.0' })
      await testbed.request('POST', '/api/v1/plugins/example/update')
      await expect.poll(() => example(testbed)).toMatchObject({ stage: 'running', version: '1.1.0', failed: '1.2.0', update: null })

      // Another box in its place, without the files: they are fetched again, sooner when the owner looks.
      await testbed.restartSimulator()
      await expect(async () => {
        await testbed.request('POST', '/api/v1/plugins/check')
        expect(await example(testbed)).toMatchObject({ stage: 'running', says: 'Hello. Started once.' })
      }).toPass({ timeout: 15_000 })
    })
  })
}
