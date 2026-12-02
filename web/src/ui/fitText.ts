// A field whose value shows whole where it can: its text shrinks, from 20 px down to 13 px, until it
// fits the field, so the longest suggested password can be read off a narrow phone. Only a longer
// one, typed by hand, scrolls in the field. Used by the password fields.
import { useLayoutEffect, type RefObject } from 'react'

/** Fits `input`'s text to its width again whenever its `text`, or whether it is `shown`, changes, and when the window does. */
export function useFitText(input: RefObject<HTMLInputElement | null>, text: string, shown: boolean) {
  useLayoutEffect(() => {
    const fit = () => {
      const field = input.current
      if (!field) return
      field.style.fontSize = ''
      if (!field.value) return
      for (let size = 20; size >= 13; size--) {
        field.style.fontSize = `${size}px`
        if (field.scrollWidth <= field.clientWidth) break
      }
    }
    fit()
    window.addEventListener('resize', fit)
    return () => window.removeEventListener('resize', fit)
  }, [input, text, shown])
}
