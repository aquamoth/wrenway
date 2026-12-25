// What every page does: things rise as they come into view, and one film at a time has sound.

const rising = document.querySelectorAll<HTMLElement>('[data-rise]')
const seen = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue
      e.target.classList.add('risen')
      seen.unobserve(e.target)
    }
  },
  { rootMargin: '0px 0px -8% 0px', threshold: 0.05 },
)
for (const el of rising) seen.observe(el)

document.addEventListener(
  'play',
  (e) => {
    const playing = e.target
    if (!(playing instanceof HTMLMediaElement) || playing.muted) return
    for (const other of document.querySelectorAll<HTMLMediaElement>('video, audio')) {
      if (other !== playing && !other.muted) other.pause()
    }
  },
  true,
)

// Silent loops play only while they are on screen, and never for someone who asked for less motion.
const still = matchMedia('(prefers-reduced-motion: reduce)')
const loops = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      const video = e.target as HTMLVideoElement
      if (e.isIntersecting && !still.matches) void video.play().catch(() => {})
      else video.pause()
    }
  },
  { threshold: 0.25 },
)
for (const v of document.querySelectorAll<HTMLVideoElement>('video[data-loop]')) loops.observe(v)
