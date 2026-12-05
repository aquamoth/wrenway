// The copy icon, two overlapping squares, which copies a text such as the Wi-Fi password or the RADIUS
// secret; a check once it has. Only where the browser can copy.
import { useEffect, useState } from 'react'

/** Copies `text`; `label` names it for a screen reader ("Copy password"). */
export function CopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false)
  // A new text hasn't been copied.
  useEffect(() => setCopied(false), [text])
  if (!navigator.clipboard) return null
  const copy = () => navigator.clipboard.writeText(text).then(() => setCopied(true), () => setCopied(false))
  return (
    <button type="button" onClick={() => void copy()} aria-label={copied ? 'Copied' : label} className="-mr-2 flex size-10 shrink-0 items-center justify-center rounded-lg text-blue-600 active:bg-blue-50">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className="size-5" aria-hidden="true">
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
