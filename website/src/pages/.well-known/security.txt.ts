import type { APIRoute } from 'astro'
import { SECURITY_EMAIL, SECURITY_FORM, to } from '../../lib/site'

// Where those who look for security problems look first (RFC 9116). It has to expire within a year.
export const GET: APIRoute = ({ site }) => {
  const expires = new Date()
  expires.setUTCMonth(expires.getUTCMonth() + 11)
  const lines = [
    `Contact: mailto:${SECURITY_EMAIL}`,
    `Contact: ${SECURITY_FORM}`,
    `Expires: ${expires.toISOString()}`,
    'Preferred-Languages: en',
    `Canonical: ${new URL(to('/.well-known/security.txt'), site)}`,
  ]
  return new Response(`${lines.join('\n')}\n`, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } })
}
