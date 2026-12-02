import { beforeEach, describe, expect, it, vi } from 'vitest'
import { UNREACHABLE } from './client'
import { IN_PLACE, SILENT, write } from './write'

const refuse = vi.hoisted(() => vi.fn())
vi.mock('../ui/Refusal', () => ({ refuse }))

/** What the client answers for a request: openapi-fetch's shape. */
const answer = (status: number, body?: unknown) =>
  Promise.resolve(status < 400 ? { data: body, response: new Response(null, { status }) } : { error: body, response: new Response(null, { status }) })

const refused = { code: 'cuts_your_own_access', message: '"tablet" is the device you are using.' }

beforeEach(() => refuse.mockClear())

describe('a write', () => {
  it('answers its data once accepted, and says nothing', async () => {
    const written = await write(answer(200, { id: '1' }))
    expect(written.data).toEqual({ id: '1' })
    expect(written.refusal).toBeUndefined()
    expect(refuse).not.toHaveBeenCalled()
  })

  it("shows a refusal in the appliance's words, and answers it", async () => {
    const written = await write(answer(409, refused))
    expect(written.refusal).toEqual(refused)
    expect(refuse).toHaveBeenCalledWith(refused.message)
  })

  it("shows a request that didn't get through in the client's words", async () => {
    await write(answer(503, UNREACHABLE))
    expect(refuse).toHaveBeenCalledWith("Couldn't reach the router. Try again.")
  })

  it('says the router refused when the answer has no words of the appliance', async () => {
    const written = await write(answer(500, ''))
    expect(written.refusal).toEqual({ code: 'refused', message: 'The router refused.' })
    expect(refuse).toHaveBeenCalledWith('The router refused.')
  })

  it("in place, leaves the appliance's refusal to the control, but not one that didn't get through", async () => {
    expect((await write(answer(422, refused), IN_PLACE)).refusal).toEqual(refused)
    expect(refuse).not.toHaveBeenCalled()
    await write(answer(503, UNREACHABLE), IN_PLACE)
    expect(refuse).toHaveBeenCalledWith(UNREACHABLE.message)
  })

  it('silent, shows nothing at all', async () => {
    await write(answer(409, refused), SILENT)
    await write(answer(503, UNREACHABLE), SILENT)
    expect(refuse).not.toHaveBeenCalled()
  })

  it('shows only what `report` says is not its own', async () => {
    const report = (r: { code: string }) => r.code !== 'activated'
    await write(answer(409, { code: 'activated', message: 'Already activated.' }), { report })
    expect(refuse).not.toHaveBeenCalled()
    await write(answer(409, refused), { report })
    expect(refuse).toHaveBeenCalledWith(refused.message)
  })
})
