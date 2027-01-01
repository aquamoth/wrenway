// The floor plans behind the network map (#419), drawn with WebGL on a canvas under the items. The
// focus bends the map (`lens` in layout.ts), so an image can't just be moved and scaled along: for each
// point of the screen the shader works out which point of the map is there, the lens the other way
// round, and shows what the plan has there. So a plan and what is placed on it always move as one, and so
// does the heatmap over it (#421, coverage.ts). The level a plan is lined up with (#519) is a trace over
// it: its dark lines alone, in light blue.
import { useEffect, useRef, useState } from 'react'
import type { Heat } from './coverage'
import { reach, type Lens } from './layout'
import type { Laid } from './plans'

const VERTEX = `#version 300 es
in vec2 corner;
void main() { gl_Position = vec4(corner, 0., 1.); }`

const FRAGMENT = `#version 300 es
precision highp float;
uniform vec2 size;      // the canvas, in its own pixels
uniform float density;  // its pixels to one of the page's
uniform vec2 reach;     // how far the focus reaches (reach in layout.ts)
uniform bool flatView;
uniform vec2 centre;
uniform float zoom;
uniform vec2 middle;    // the plan's, on the map
uniform vec2 extent;    // its size there, before it is turned
uniform int turns;
uniform sampler2D image;
uniform float strength; // how much it covers what is under it
uniform bool trace;     // its dark alone, in TRACE
const vec3 TRACE = vec3(.15, .39, .92);
out vec4 colour;
void main() {
  vec2 p = vec2(gl_FragCoord.x - size.x / 2., size.y / 2. - gl_FragCoord.y) / density;
  vec2 e = p / reach;
  // lens draws a point s out at s / (1 + s^4)^(1/4); this is that the other way round.
  float left = flatView ? 1. : 1. - dot(e, e) * dot(e, e);
  vec2 m = p * pow(max(left, 1e-6), -.25) / zoom + centre - middle;
  for (int i = 0; i < turns; i++) m = vec2(m.y, -m.x);
  vec2 at = m / extent + .5;
  vec4 there = texture(image, at);
  bool on = left > 0. && all(greaterThanEqual(at, vec2(0.))) && all(lessThanEqual(at, vec2(1.)));
  if (trace) there = vec4(TRACE, 1.) * (there.a - dot(there.rgb, vec3(.3, .59, .11)));
  colour = on ? there * strength : vec4(0.);
}`

/** How much of what is under it a plan covers. A heatmap's own pixels say it. */
const PLAN = 0.8
const TRACE = 0.5

type Gl = { gl: WebGL2RenderingContext; at: (name: string) => WebGLUniformLocation | null; textures: Map<string, WebGLTexture>; heats: Map<Heat, WebGLTexture> }

function start(canvas: HTMLCanvasElement): Gl | undefined {
  const gl = canvas.getContext('webgl2', { premultipliedAlpha: true })
  if (!gl) return undefined
  const program = gl.createProgram()
  for (const [type, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]] as const) {
    const shader = gl.createShader(type)!
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    gl.attachShader(program, shader)
  }
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return undefined
  gl.useProgram(program)
  // One triangle over the whole canvas.
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW)
  const corner = gl.getAttribLocation(program, 'corner')
  gl.enableVertexAttribArray(corner)
  gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0)
  gl.enable(gl.BLEND)
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
  return { gl, at: (name) => gl.getUniformLocation(program, name), textures: new Map(), heats: new Map() }
}

function texture({ gl }: Gl, image: HTMLImageElement): WebGLTexture {
  const made = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, made)
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image)
  gl.generateMipmap(gl.TEXTURE_2D)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  // Far out, a plan is squeezed much more one way than the other.
  const sharper = gl.getExtension('EXT_texture_filter_anisotropic')
  if (sharper) gl.texParameteri(gl.TEXTURE_2D, sharper.TEXTURE_MAX_ANISOTROPY_EXT, 8)
  return made
}

function heatTexture({ gl }: Gl, { width, height, pixels }: Heat): WebGLTexture {
  const made = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, made)
  // Its colours are multiplied already.
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  return made
}

type PlanCanvasProps = {
  plans: Laid[]
  /** The plans these are lined up with. */
  trace?: Laid[]
  view: Lens
  /** The heatmap over each plan that has one, by the plan's id. */
  heat?: Map<string, Heat>
}

const NONE: Laid[] = []

export function PlanCanvas(props: PlanCanvasProps) {
  // A browser may take the drawing away, as from a page long in the background: a new canvas then.
  const [canvases, setCanvases] = useState(0)
  return <Canvas key={canvases} {...props} onLost={() => setCanvases((n) => n + 1)} />
}

function Canvas({ plans, trace = NONE, view, heat, onLost }: PlanCanvasProps & { onLost: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const drawing = useRef<Gl | undefined>(undefined)
  const images = useImages(plans, trace)
  const lost = useRef(onLost)
  const [able, setAble] = useState(true)

  useEffect(() => {
    const el = canvas.current!
    drawing.current = start(el)
    // Known only once there is a canvas to ask.
    setAble(!!drawing.current)
    const over = () => lost.current()
    el.addEventListener('webglcontextrestored', over)
    const hold = (e: Event) => e.preventDefault()
    el.addEventListener('webglcontextlost', hold)
    return () => {
      el.removeEventListener('webglcontextrestored', over)
      el.removeEventListener('webglcontextlost', hold)
      const now = drawing.current
      if (now) for (const made of [...now.textures.values(), ...now.heats.values()]) now.gl.deleteTexture(made)
      drawing.current = undefined
    }
  }, [])

  useEffect(() => {
    const el = canvas.current
    const now = drawing.current
    if (!el || !now) return
    const { gl, at, textures, heats } = now
    const shown = new Set(heat?.values())
    for (const [old, made] of heats) {
      if (shown.has(old)) continue
      gl.deleteTexture(made)
      heats.delete(old)
    }
    const density = window.devicePixelRatio || 1
    const [w, h] = [Math.round(view.w * density), Math.round(view.h * density)]
    if (el.width !== w || el.height !== h) [el.width, el.height] = [w, h]
    gl.viewport(0, 0, w, h)
    gl.clearColor(0, 0, 0, 0)
    gl.clear(gl.COLOR_BUFFER_BIT)
    const far = reach(view)
    gl.uniform2f(at('size'), w, h)
    gl.uniform1f(at('density'), density)
    gl.uniform2f(at('reach'), far.x, far.y)
    gl.uniform1i(at('flatView'), view.flat ? 1 : 0)
    gl.uniform2f(at('centre'), view.centre.x, view.centre.y)
    gl.uniform1f(at('zoom'), view.zoom)
    const draw = (plan: Laid, strength: number) => {
      const image = images.get(plan.image)
      if (!image) return
      const made = textures.get(plan.image) ?? texture(now, image)
      textures.set(plan.image, made)
      gl.bindTexture(gl.TEXTURE_2D, made)
      gl.uniform2f(at('middle'), plan.x, plan.y)
      gl.uniform2f(at('extent'), plan.w, plan.h)
      gl.uniform1i(at('turns'), plan.turns)
      gl.uniform1f(at('strength'), strength)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
    }
    gl.uniform1i(at('trace'), 0)
    for (const plan of plans) {
      draw(plan, PLAN)
      if (!images.has(plan.image)) continue
      const over = heat?.get(plan.id)
      if (!over) continue
      const warm = heats.get(over) ?? heatTexture(now, over)
      heats.set(over, warm)
      gl.bindTexture(gl.TEXTURE_2D, warm)
      gl.uniform1f(at('strength'), 1)
      // Multiplied with the plan, so that its walls and words show through; as it is where the plan is see-through.
      gl.blendFuncSeparate(gl.DST_COLOR, gl.ONE_MINUS_SRC_ALPHA, gl.ZERO, gl.ONE)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      gl.blendFuncSeparate(gl.ONE_MINUS_DST_ALPHA, gl.ONE, gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
    }
    gl.uniform1i(at('trace'), 1)
    for (const plan of trace) draw(plan, TRACE)
  })

  return (
    <>
      <canvas ref={canvas} aria-hidden="true" data-drawn={able ? plans.filter((p) => images.has(p.image)).length : 0} data-trace={able ? trace.filter((p) => images.has(p.image)).length : 0} data-heat={able ? (heat?.size ?? 0) : 0} className="pointer-events-none absolute inset-0 size-full" />
      {!able && plans.length > 0 && <p className="absolute inset-x-0 top-0 px-4 text-center text-sm text-slate-500">This browser can't draw floor plans: turn on hardware acceleration in its settings.</p>}
    </>
  )
}

/** The images of plans by their hash, each once it is here. */
function useImages(...plans: Laid[][]): Map<string, HTMLImageElement> {
  const [images, setImages] = useState(() => new Map<string, HTMLImageElement>())
  const wanted = [...new Set(plans.flat().map((p) => p.image))].sort().join(' ')
  useEffect(() => {
    let live = true
    for (const hash of wanted.split(' ').filter(Boolean)) {
      const image = new Image()
      image.onload = () => live && setImages((had) => (had.has(hash) ? had : new Map(had).set(hash, image)))
      image.src = `/api/v1/floor-plans/images/${hash}`
    }
    return () => {
      live = false
    }
  }, [wanted])
  return images
}
