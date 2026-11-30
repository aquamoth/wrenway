// The check page's firmware row: the installed version (`GET /api/v1/system`), in a neutral colour.
// Nothing is checked until signed release metadata exists, so the row says nothing about updates,
// offers no button and reads the same with internet and without (the owner's call, issue #42).
// With that metadata, the version's colour carries what the check found (docs/design/first-boot.md).
import { useEffect, useState } from 'react'
import { api } from '../../api/client'
import { cx } from '../../ui/cx'
import { GREY } from './internet'
import { row, RowContent } from './RowContent'

export function FirmwareRow() {
  const [version, setVersion] = useState<string>()
  useEffect(() => {
    let current = true
    // Should the core not answer, the row simply stays without a version.
    api.GET('/api/v1/system').then(
      ({ data }) => {
        if (current && data) setVersion(data.status.version)
      },
      () => {},
    )
    return () => {
      current = false
    }
  }, [])

  // The row and its status line are drawn before the version arrives (a no-break space holds the
  // line), so nothing moves when it does.
  return (
    <div className={cx(row, 'mt-3')}>
      <RowContent icon="⬆️" name="Firmware" status={version ?? '\u00a0'} color={GREY} />
    </div>
  )
}
