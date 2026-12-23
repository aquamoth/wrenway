// The admin password the router gave a device it adopted (#205), as the value of a row of its
// details, masked: the eye shows it and the copy icon copies it without showing it, each fetching it
// only then, so it is on the page only while shown.
import { useState } from 'react'
import { api } from '../api/client'
import { write } from '../api/write'
import { cx } from '../ui/cx'
import { CopyButton } from '../ui/CopyButton'
import { Eye } from '../ui/PasswordField'

export function AdminPassword({ id }: { id: string }) {
  const [shown, setShown] = useState<string>()
  const fetchPassword = async () => {
    const { data } = await write(api.GET('/api/v1/infrastructure/{id}/admin-password', { params: { path: { id } } }))
    return data?.admin_password
  }
  const toggle = async () => setShown(shown === undefined ? await fetchPassword() : undefined)
  return (
    <span className="inline-flex max-w-full items-center gap-1 align-middle">
      <code aria-label="Admin password" className={cx('font-mono', shown !== undefined && 'select-all')}>
        {shown ?? '••••••••'}
      </code>
      <button
        type="button"
        aria-label={shown === undefined ? 'Show admin password' : 'Hide admin password'}
        onClick={() => void toggle()}
        className="-my-1.5 flex size-8 shrink-0 items-center justify-center rounded-lg text-slate-400 active:bg-slate-100 active:text-slate-600 [&_svg]:size-5"
      >
        <Eye open={shown === undefined} />
      </button>
      <CopyButton fetchText={fetchPassword} label="Copy admin password" inline />
    </span>
  )
}
