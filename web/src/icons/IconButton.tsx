// The icon at the head of a device's or an access group's sheet, as a button: a tap opens the icon
// picker over the sheet (./IconPicker.tsx), which saves the icon picked at once.
import { useOpenSheet } from '../ui/sheets'
import { Icon } from './Icon'
import { IconPicker, type PickerProps } from './IconPicker'

export function IconButton({ current, fallback, likely, save }: Omit<PickerProps, 'open' | 'onClose'>) {
  const openSheet = useOpenSheet()
  return (
    <button
      type="button"
      aria-label="Change icon"
      onClick={() => openSheet((sheet) => <IconPicker current={current} fallback={fallback} likely={likely} save={save} {...sheet} />)}
      className="flex size-14 shrink-0 items-center justify-center rounded-2xl bg-white text-slate-700 shadow-sm active:bg-slate-100"
    >
      <Icon name={current} fallback={fallback} size={34} />
    </button>
  )
}
