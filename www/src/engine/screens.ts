/** The six screens in the paper world. The one the visitor plays on shows the game; the others show Nightjar's Home,
 *  somebody's work, or nothing. A screen's picture goes to the window as it is: only the film's grain is added. */

import { type GL, type Program, buffer, program, sampler, set } from './gl.ts'
import { film } from './light.ts'
import { type Vec3, add, cross, scale, sub, unit } from './math.ts'
import type { Screen, StageFile } from './stage.ts'

const vertex = `
layout(location=0) in vec3 corner; layout(location=1) in vec2 spot;
uniform mat4 view; uniform vec3 shift; out vec2 uv; out vec3 at;
void main(){ uv=spot; at=corner+shift; gl_Position=view*vec4(at,1.); }`

const fragment = `
in vec2 uv; in vec3 at; out vec4 o;
uniform sampler2D game, home; uniform vec4 part; uniform vec3 eye, normal, sheen;
uniform float play, idle, size; ${film}
void main(){
  vec2 e=min(uv,1.-uv)*vec2(size,1.);
  vec3 glass=vec3(.012,.012,.018);
  vec3 way=normalize(eye-at);
  // the room in the glass: a soft window of light that moves with the camera
  vec3 r=reflect(-way,normal);
  glass+=sheen*(.035*smoothstep(.35,.0,abs(r.x+.25*r.z-.18))+.02*smoothstep(-.1,.9,r.z));
  vec3 c=glass;
  vec3 menu=texture(home,mix(part.xy,part.zw,uv)).rgb;
  c=mix(c,menu,idle);
  vec3 now=texture(game,vec2(uv.x,1.-uv.y)).rgb;
  c=mix(c,now,play);
  c*=smoothstep(0.,.012,min(e.x,e.y))*.25+.75;
  o=print(c);
}`

/** What a screen shows, each from 0 to 1. */
export interface Show {
  play: number
  idle: number
}

export interface Pictures {
  game: WebGLTexture
  /** The game's width in pixels. */
  wide: number
  /** What screens show that don't play: one picture for all of them, and which part of it belongs to which screen. */
  home: WebGLTexture
  parts: Partial<Record<Screen, readonly [number, number, number, number]>>
  /** The room's light in the glass. */
  sheen: Vec3
}

export interface Panel {
  name: Screen
  room: number
  corners: Vec3[]
  middle: Vec3
  normal: Vec3
  width: number
  height: number
}

export class Screens {
  readonly panels: Record<Screen, Panel>
  private readonly gl: GL
  private readonly program: Program
  private readonly array: WebGLVertexArrayObject
  private readonly order: Screen[]

  constructor(gl: GL, file: StageFile) {
    this.gl = gl
    this.program = program(gl, vertex, fragment)
    this.order = Object.keys(file.screens) as Screen[]
    const rows: number[] = []
    const panels = {} as Record<Screen, Panel>
    for (const name of this.order) {
      const { room, corners } = file.screens[name]
      const [a, b, c, d] = corners as [Vec3, Vec3, Vec3, Vec3]
      const normal = unit(cross(sub(b, a), sub(d, a)))
      const lift = scale(normal, 0.0012)
      const raised = [a, b, c, d].map((p) => add(p, lift)) as [Vec3, Vec3, Vec3, Vec3]
      panels[name] = { name, room, corners: raised, middle: scale(raised.reduce(add), 0.25), normal, width: Math.hypot(...sub(b, a)), height: Math.hypot(...sub(d, a)) }
      const spots = [[0, 1], [1, 1], [1, 0], [0, 0]] as const
      for (const i of [0, 1, 2, 0, 2, 3] as const) rows.push(...(raised[i as 0] as Vec3), ...(spots[i as 0] as readonly [number, number]))
    }
    this.panels = panels
    this.array = gl.createVertexArray()
    gl.bindVertexArray(this.array)
    buffer(gl, new Float32Array(rows), [
      { spot: 0, size: 3, type: gl.FLOAT, stride: 20 },
      { spot: 1, size: 2, type: gl.FLOAT, stride: 20, offset: 12 },
    ])
    gl.bindVertexArray(null)
  }

  ready(): boolean {
    return this.program.ready()
  }

  draw(view: Float32Array, eye: Vec3, pictures: Pictures, shows: Record<Screen, Show>, past: number, veil: readonly number[]) {
    const { gl, program: p } = this
    p.use()
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, pictures.game)
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, pictures.home)
    sampler(gl, p, 'game', 0)
    sampler(gl, p, 'home', 1)
    set(gl, p, { view, eye, sheen: pictures.sheen, veil })
    gl.bindVertexArray(this.array)
    this.order.forEach((name, i) => {
      const panel = this.panels[name]
      set(gl, p, { shift: [name === 'train' ? 0 : past, 0, 0], part: pictures.parts[name] ?? [0, 0, 1, 1], normal: panel.normal, size: panel.width / panel.height, play: shows[name].play, idle: shows[name].idle })
      gl.drawArrays(gl.TRIANGLES, i * 6, 6)
    })
    gl.bindVertexArray(null)
  }
}
