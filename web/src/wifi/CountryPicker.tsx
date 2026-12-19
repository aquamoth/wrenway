// The country the box is in (#274): one label, and a picker of every country the appliance lists, by
// name (`GET /api/v1/wifi/countries`, asked once per page). The box's own radio follows that
// country's rules. It shows what it is given: the saved country, or the one the time zone suggests.
//
// While the page can't reach the router it can't be changed, with "Can't reach the router" as its
// tooltip (ui/send.ts).
import { useEffect, useId, useState } from 'react'
import { api, type Schemas } from '../api/client'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'

type Country = Schemas['Country']

/** The countries, once the appliance listed them; asked again by the next picker when it didn't answer. */
let listed: Promise<Country[]> | null = null

function useCountries(): Country[] | undefined {
  const [countries, setCountries] = useState<Country[]>()
  useEffect(() => {
    let current = true
    listed ??= api.GET('/api/v1/wifi/countries').then(({ data }) => {
      if (!data) listed = null
      return data ?? []
    })
    listed.then(
      (answered) => current && setCountries(answered),
      () => {
        listed = null
      },
    )
    return () => {
      current = false
    }
  }, [])
  return countries
}

export function CountryPicker({ value, onChange }: {
  /** The country shown, by its code; empty for none. */
  value: string
  onChange: (code: string) => void
}) {
  const id = useId()
  const { hint } = useSend()
  const countries = useCountries()
  return (
    <div>
      <label htmlFor={id} className="text-sm font-semibold text-slate-500">Country</label>
      <select
        id={id}
        value={value}
        disabled={!!hint}
        {...blocked(hint)}
        onChange={(e) => onChange(e.target.value)}
        className={cx('mt-2 min-h-12 w-full rounded-xl bg-white px-3 text-lg font-semibold shadow-sm ring-1 ring-slate-200 outline-none focus:ring-2 focus:ring-blue-500', hint && 'cursor-not-allowed text-slate-400')}
      >
        {value === '' && <option value="" disabled>Choose a country</option>}
        {/* Until the list comes, the country shown by its code. */}
        {!countries?.some((c) => c.code === value) && value !== '' && <option value={value}>{value}</option>}
        {countries?.map((c) => <option key={c.code} value={c.code}>{c.name}</option>)}
      </select>
    </div>
  )
}
