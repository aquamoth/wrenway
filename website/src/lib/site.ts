/** The public repository: the one address the site names. */
export const REPO = 'https://github.com/aquamoth/wrenway'
/** The newest Stable release, with its files. */
export const DOWNLOADS = `${REPO}/releases/latest`
/** GitHub's form for a security problem, which only the maintainer can read. */
export const SECURITY_FORM = `${REPO}/security/advisories/new`

/** Where a security problem is reported: a mailbox at the address the site is built for (`SITE_URL`). */
export const SECURITY_EMAIL = `security@${new URL(import.meta.env.SITE).hostname.replace(/^www\./, '')}`

/** A path of this site's own, wherever the site is served from (`BASE_PATH`). */
export function to(path: string): string {
  return `${import.meta.env.BASE_URL.replace(/\/$/, '')}/${path.replace(/^\//, '')}`
}

/** "0:42", for a length or a moment in a film. */
export function clock(seconds: number): string {
  const whole = Math.round(seconds)
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`
}
