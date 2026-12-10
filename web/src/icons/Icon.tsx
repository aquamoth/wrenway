// An icon, by the name a device's or an access group's spec keeps (./name.ts), drawn in a 24-unit
// square SVG, 1em square unless told otherwise, so it sits in a line of text, a button or the network
// map's SVG alike (`x`, `y`). One of Tabler's outline icons is drawn as its paths, in the colour of the
// text around it. An image of one's own (#225, `upload:<hash>`) is drawn as an <image> in the same
// square, as the appliance serves it. With no name, or one the web UI can't draw (of another form, not
// in the pack, or an image the appliance doesn't serve), it draws `fallback`, which must be in the main
// bundle (./bundled.ts). While the chunk with a Tabler shape loads it draws an empty square of the same
// size, so nothing moves.
//
// The name it draws is on the SVG as `data-icon`, for the tests.
import { useState, type ReactNode } from 'react'
import { parseIcon, tablerIcon, uploadedImage } from './name'
import { useShape } from './shapes'

type IconProps = {
  name?: string | null
  fallback: string
  /** Its width and height: a length, `1em` unless given. */
  size?: number | string
  x?: number
  y?: number
  className?: string
  /** A name for it, where it says something the text beside it doesn't; else it is hidden from assistive technology. */
  label?: string
}

export function Icon(props: IconProps) {
  const parsed = parseIcon(props.name)
  // Keyed by the image, so one that failed to load is tried again once the name changes.
  return parsed?.pack === 'upload' ? <Uploaded key={parsed.hash} hash={parsed.hash} {...props} /> : <Drawn {...props} />
}

/** One of Tabler's icons, or the fallback. */
function Drawn({ name, fallback, ...frame }: IconProps) {
  const shape = useShape(tablerIcon(name))
  const backup = useShape(tablerIcon(fallback))
  const [drawn, paths] = shape ? [name, shape] : shape === null ? [fallback, backup] : [undefined, undefined]
  return (
    <Square drawn={drawn ?? undefined} {...frame}>
      {paths?.map((path, i) => (typeof path === 'string' ? <path key={i} d={path} /> : <path key={i} {...path} />))}
    </Square>
  )
}

/** An image of one's own, as the appliance serves it; the fallback when it can't be loaded. */
function Uploaded({ hash, name, fallback, ...frame }: IconProps & { hash: string }) {
  const [failed, setFailed] = useState(false)
  if (failed) return <Drawn name={fallback} fallback={fallback} {...frame} />
  return (
    <Square drawn={name ?? undefined} {...frame}>
      <image href={uploadedImage(hash)} width={24} height={24} preserveAspectRatio="xMidYMid slice" style={{ clipPath: 'inset(0 round 4px)' }} onError={() => setFailed(true)} />
    </Square>
  )
}

/** The 24-unit square every icon is drawn in. */
function Square({ drawn, size = '1em', x, y, className, label, children }: Omit<IconProps, 'name' | 'fallback'> & { drawn?: string; children: ReactNode }) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      x={x}
      y={y}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      data-icon={drawn}
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      focusable="false"
    >
      {children}
    </svg>
  )
}
