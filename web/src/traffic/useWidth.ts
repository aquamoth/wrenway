// How wide an element is, in pixels, as it changes; 0 until it is on the page.
import { useLayoutEffect, useState, type RefObject } from 'react'

export function useWidth(element: RefObject<Element | null>): number {
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    const it = element.current
    if (!it) return
    setWidth(it.clientWidth)
    const observer = new ResizeObserver(() => setWidth(it.clientWidth))
    observer.observe(it)
    return () => observer.disconnect()
  }, [element])
  return width
}
