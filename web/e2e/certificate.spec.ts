// How the test browser trusts a core: by its certificate's pinned key, and nothing else.
import crypto from 'node:crypto'
import { chromium } from '@playwright/test'
import { browserArgs, expect, test } from './testbed'

test('the test browser trusts only the certificate it pinned', async ({ testbed }) => {
  await testbed.start()
  const otherKey = crypto.createHash('sha256').update('another appliance').digest('base64')
  const stranger = await chromium.launch({ args: browserArgs(otherKey) })

  try {
    const page = await stranger.newPage()
    await expect(page.goto(testbed.url)).rejects.toThrow(/ERR_CERT_AUTHORITY_INVALID/)
    await expect((await testbed.phone()).goto('/')).resolves.toBeTruthy()
  } finally {
    await stranger.close()
  }
})
