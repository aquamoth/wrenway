// Whether an element can be seen now (#386): the page is in front, and the element on the screen.
import { useEffect, useState, type RefObject } from 'react'

export function useOnScreen(element: RefObject<Element | null>): boolean {
  const [on, setOn] = useState(false)
  useEffect(() => {
    if (!element.current) return
    let inside = false
    const look = () => setOn(inside && document.visibilityState === 'visible')
    const observer = new IntersectionObserver((entries) => {
      inside = entries[entries.length - 1].isIntersecting
      look()
    })
    observer.observe(element.current)
    document.addEventListener('visibilitychange', look)
    return () => {
      observer.disconnect()
      document.removeEventListener('visibilitychange', look)
    }
  }, [element])
  return on
}
