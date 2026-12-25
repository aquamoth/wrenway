/** The public repository: the one address the site names. */
export const REPO = 'https://github.com/aquamoth/wrenway'
export const RELEASES = `${REPO}/releases`

/** A path of this site's own, wherever the site is served from (`BASE_PATH`). */
export function to(path: string): string {
  return `${import.meta.env.BASE_URL.replace(/\/$/, '')}/${path.replace(/^\//, '')}`
}

/** "0:42", for a length or a moment in a film. */
export function clock(seconds: number): string {
  const whole = Math.round(seconds)
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`
}
