// An image of one's own as a device's icon at phone width (#225): uploaded from the picker's Upload
// tile on the device's sheet, it shows at the sheet's head and on the map, drawn from what the
// appliance serves. The image is made here, never a real photo. What the appliance takes and refuses,
// and what it keeps, is the core's API tests' (crates/core/tests/api/uploaded_icons.rs).
import { crc32, deflateSync } from 'node:zlib'
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

const DESKTOP = '02:00:00:00:00:01'

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
const onMap = (page: Page, name: string) => map(page).getByRole('button', { name: new RegExp(`^${name} `) })

/** A PNG chunk of `kind` holding `data`. */
function chunk(kind: string, data: Buffer): Buffer {
  const length = Buffer.alloc(4)
  length.writeUInt32BE(data.length)
  const body = Buffer.concat([Buffer.from(kind, 'latin1'), data])
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(body))
  return Buffer.concat([length, body, crc])
}

/** A `width` by `height` PNG, an orange and blue gradient. */
function png(width: number, height: number): Buffer {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, 2, 0, 0, 0], 8) // 8 bits, RGB
  const rows = Buffer.alloc((width * 3 + 1) * height)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) rows.set([255, (x * 4) % 256, (y * 4) % 256], y * (width * 3 + 1) + 1 + x * 3)
  }
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
  return Buffer.concat([signature, chunk('IHDR', header), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))])
}

test('an image uploaded from the picker on a device’s sheet is its icon, on the sheet and on the map', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const id = await testbed.device(DESKTOP, 'desktop', 'home')
  await testbed.sim('lease', DESKTOP, '--port', '2')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await onMap(page, 'desktop').click()
  const sheet = page.getByRole('dialog', { name: 'desktop' })
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  const picker = page.getByRole('dialog', { name: 'Choose an icon' })
  const served = page.waitForResponse((response) => /\/api\/v1\/icons\/[0-9a-f]{64}$/.test(response.url()) && response.status() === 200)

  await picker.getByLabel('Upload an image').setInputFiles({ name: 'desktop.png', mimeType: 'image/png', buffer: png(96, 64) })

  await expect(picker).toHaveCount(0)
  const { body } = await testbed.get(`/api/v1/devices/${id}`)
  const name = (body as { spec: { icon?: string } }).spec.icon
  expect(name).toMatch(/^upload:[0-9a-f]{64}$/)
  const head = sheet.getByRole('button', { name: 'Change icon' })
  await expect(head.locator(`svg[data-icon="${name}"] image`)).toHaveAttribute('href', `/api/v1/icons/${name!.slice('upload:'.length)}`)
  expect((await served).headers()['content-type']).toBe('image/png')
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)
  await expect(onMap(page, 'desktop').locator(`svg[data-icon="${name}"]`)).toBeVisible()

  await onMap(page, 'desktop').click()
  await head.click()
  await expect(picker.getByRole('region', { name: 'Likely' }).getByRole('button', { name: 'Your image', pressed: true })).toBeVisible()
})

test('an image the appliance doesn’t take is refused in its words, and the icon stays', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const id = await testbed.device(DESKTOP, 'desktop', 'home')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#devices')
  await page.getByRole('main').getByRole('button', { name: /^desktop/ }).click()
  const sheet = page.getByRole('dialog', { name: 'desktop' })
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  const picker = page.getByRole('dialog', { name: 'Choose an icon' })

  await picker.getByLabel('Upload an image').setInputFiles({ name: 'notes.png', mimeType: 'image/png', buffer: Buffer.from('not an image') })

  await expect(page.getByText('Choose a PNG, JPEG or WebP image.')).toBeVisible()
  await expect(picker).toBeVisible()
  const { body } = await testbed.get(`/api/v1/devices/${id}`)
  expect((body as { spec: { icon?: string } }).spec.icon).toBeUndefined()
})
