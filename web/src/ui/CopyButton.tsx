// The copy icon, two overlapping squares, which copies a text such as the Wi-Fi password, the RADIUS
// secret or an address; a check once it has. Only where the browser can copy.
//
// At the end of a row it is a 40-pixel target that reaches into the row's padding (the password, the
// secret). `inline`, right after a value in a line of text or a row of details (an address, #203), it
// is smaller and keeps the line's height, so the layout stays as calm as without it.
import { useEffect, useState, type ReactNode } from 'react'
import { cx } from './cx'

/**
 * Copies `text`, or what `fetchText` fetches when pressed, a secret the page never holds before
 * (an adopted switch's admin password, #205); `label` names it for a screen reader ("Copy password").
 */
export function CopyButton({ text, fetchText, label, inline = false }: {
  text?: string
  fetchText?: () => Promise<string | undefined>
  label: string
  inline?: boolean
}) {
  const [copied, setCopied] = useState(false)
  // A new text hasn't been copied.
  useEffect(() => setCopied(false), [text])
  if (!navigator.clipboard) return null
  const copy = () => {
    const written = fetchText ? copyFetched(fetchText) : navigator.clipboard.writeText(text ?? '')
    return written.then(() => setCopied(true), () => setCopied(false))
  }
  return (
    <button
      type="button"
      onClick={() => void copy()}
      aria-label={copied ? 'Copied' : label}
      className={cx('flex shrink-0 items-center justify-center rounded-lg text-blue-600 active:bg-blue-50', inline ? '-my-1.5 size-8' : '-mr-2 size-10')}
    >
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className={inline ? 'size-4' : 'size-5'} aria-hidden="true">
        {copied ? (
          <path d="M5 12.5l4.5 4.5L19 7.5" />
        ) : (
          <>
            <rect x="8" y="8" width="12" height="12" rx="2" />
            <path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2" />
          </>
        )}
      </svg>
    </button>
  )
}

/**
 * Copies a text fetched on the press. A browser lets a page write the clipboard only in the press's
 * moment, which a fetch can outlast (Safari), so where it can, the clipboard is handed the fetch
 * itself, a `ClipboardItem` that waits for it.
 */
async function copyFetched(fetchText: () => Promise<string | undefined>): Promise<void> {
  const fetched = fetchText().then((text) => {
    if (text === undefined) throw new Error('nothing to copy')
    return text
  })
  if (typeof ClipboardItem !== 'undefined' && navigator.clipboard.write) {
    const blob = fetched.then((text) => new Blob([text], { type: 'text/plain' }))
    await navigator.clipboard.write([new ClipboardItem({ 'text/plain': blob })])
  } else {
    await navigator.clipboard.writeText(await fetched)
  }
}

/**
 * An IP address shown as a value, with the copy icon right after it, which copies the bare address
 * (`address`) whatever `children` show beside it, such as "(old)" for a device moving away from it.
 */
export function Address({ address, children, label = 'Copy address' }: { address: string; children?: ReactNode; label?: string }) {
  return (
    <span className="inline-flex max-w-full items-center gap-1 align-middle">
      <span className="truncate">{children ?? address}</span>
      <CopyButton text={address} label={label} inline />
    </span>
  )
}
