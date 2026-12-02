import { afterEach, describe, expect, it, vi } from 'vitest'
import { FILE_REQUEST_WITHIN, REQUEST_WITHIN, UNREACHABLE, within } from './client'

/** A router that answers `ms` milliseconds after the request, unless the request is abandoned first. */
function answersAfter(ms: number) {
  vi.stubGlobal('fetch', (_: Request, init?: RequestInit) =>
    new Promise<Response>((resolve, reject) => {
      const t = setTimeout(() => resolve(new Response('{"ok":true}', { status: 200 })), ms)
      init?.signal?.addEventListener('abort', () => {
        clearTimeout(t)
        reject(new DOMException('aborted', 'AbortError'))
      })
    }),
  )
}

const request = () => new Request('https://router.example/api/v1/system/restore', { method: 'POST' })

afterEach(() => vi.unstubAllGlobals())

describe('a request', () => {
  it('answered within its time limit gets the answer', async () => {
    answersAfter(10)
    const response = await within(200)(request())
    expect(response.status).toBe(200)
    expect(await response.json()).toEqual({ ok: true })
  })

  it("answered later is abandoned, and the client answers that it didn't get through", async () => {
    answersAfter(200)
    const response = await within(20)(request())
    expect(response.status).toBe(503)
    expect(await response.json()).toEqual(UNREACHABLE)
  })

  it('that carries a configuration file may take longer than any other', () => {
    expect(FILE_REQUEST_WITHIN).toBeGreaterThanOrEqual(30_000)
    expect(FILE_REQUEST_WITHIN).toBeGreaterThan(REQUEST_WITHIN)
  })
})
