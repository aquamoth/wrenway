// The floor plans behind the network map (#419), drawn with WebGL on a canvas under the items. The
// focus bends the map (`lens` in layout.ts), so an image can't just be moved and scaled along: for each
// point of the screen the shader works out which point of the map is there, the lens the other way
// round, and shows what the plan has there. So a plan and what is placed on it always move as one.
import { useEffect, useRef, useState } from 'react'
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
uniform sampler2D plan;
out vec4 colour;
void main() {
  vec2 p = vec2(gl_FragCoord.x - size.x / 2., size.y / 2. - gl_FragCoord.y) / density;
  vec2 e = p / reach;
  // lens draws a point s out at s / (1 + s^4)^(1/4); this is that the other way round.
  float left = flatView ? 1. : 1. - dot(e, e) * dot(e, e);
  vec2 m = p * pow(max(left, 1e-6), -.25) / zoom + centre - middle;
  for (int i = 0; i < turns; i++) m = vec2(m.y, -m.x);
  vec2 at = m / extent + .5;
  vec4 there = texture(plan, at);
  bool on = left > 0. && all(greaterThanEqual(at, vec2(0.))) && all(lessThanEqual(at, vec2(1.)));
  colour = on ? there * .8 : vec4(0.);
}`

type Gl = { gl: WebGL2RenderingContext; at: (name: string) => WebGLUniformLocation | null; textures: Map<string, WebGLTexture> }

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
  return { gl, at: (name) => gl.getUniformLocation(program, name), textures: new Map() }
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

export function PlanCanvas({ plans, view }: { plans: Laid[]; view: Lens }) {
  // A browser may take the drawing away, as from a page long in the background: a new canvas then.
  const [canvases, setCanvases] = useState(0)
  return <Canvas key={canvases} plans={plans} view={view} onLost={() => setCanvases((n) => n + 1)} />
}

function Canvas({ plans, view, onLost }: { plans: Laid[]; view: Lens; onLost: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const drawing = useRef<Gl | undefined>(undefined)
  const images = useImages(plans)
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
      for (const made of drawing.current?.textures.values() ?? []) drawing.current?.gl.deleteTexture(made)
      drawing.current = undefined
    }
  }, [])

  useEffect(() => {
    const el = canvas.current
    const now = drawing.current
    if (!el || !now) return
    const { gl, at, textures } = now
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
    for (const plan of plans) {
      const image = images.get(plan.image)
      if (!image) continue
      const made = textures.get(plan.image) ?? texture(now, image)
      textures.set(plan.image, made)
      gl.bindTexture(gl.TEXTURE_2D, made)
      gl.uniform2f(at('middle'), plan.x, plan.y)
      gl.uniform2f(at('extent'), plan.w, plan.h)
      gl.uniform1i(at('turns'), plan.turns)
      gl.drawArrays(gl.TRIANGLES, 0, 3)
    }
  })

  return (
    <>
      <canvas ref={canvas} aria-hidden="true" data-drawn={able ? plans.filter((p) => images.has(p.image)).length : 0} className="pointer-events-none absolute inset-0 size-full" />
      {!able && plans.length > 0 && <p className="absolute inset-x-0 top-0 px-4 text-center text-sm text-slate-500">This browser can't draw floor plans: turn on hardware acceleration in its settings.</p>}
    </>
  )
}

/** The plans' images by their hash, each once it is here. */
function useImages(plans: Laid[]): Map<string, HTMLImageElement> {
  const [images, setImages] = useState(() => new Map<string, HTMLImageElement>())
  const wanted = [...new Set(plans.map((p) => p.image))].sort().join(' ')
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
