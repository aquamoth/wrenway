// An icon, by the name a device's or an access group's spec keeps (./name.ts): an outline icon of
// Tabler's, drawn as an inline SVG in the colour of the text around it, 1em square unless told
// otherwise, so it sits in a line of text, a button or the network map's SVG alike (`x`, `y`). With no
// name, or one the web UI can't draw (of another form, or not in the pack), it draws `fallback`,
// which must be in the main bundle (./bundled.ts). While the chunk with its shape loads it draws an
// empty square of the same size, so nothing moves.
//
// The name it draws is on the SVG as `data-icon`, for the tests. An uploaded image (#225,
// `upload:<hash>`) will be one more kind of name drawn here, as an <image> in the same square.
import { parseIcon } from './name'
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

export function Icon({ name, fallback, size = '1em', x, y, className, label }: IconProps) {
  const own = parseIcon(name)?.icon
  const shape = useShape(own)
  const backup = useShape(parseIcon(fallback)?.icon)
  const [drawn, paths] = shape ? [name, shape] : shape === null ? [fallback, backup] : [undefined, undefined]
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
      data-icon={drawn ?? undefined}
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      focusable="false"
    >
      {paths?.map((path, i) => (typeof path === 'string' ? <path key={i} d={path} /> : <path key={i} {...path} />))}
    </svg>
  )
}
