/** The tunnel: a black sheet of card that slides past the train's window. */

import { type GL, type Program, program, set } from './gl.ts'
import type { Lens } from './lens.ts'
import { ease } from './math.ts'

const vertex = `
uniform mat4 view; uniform vec4 where; uniform float far; out vec2 p;
void main(){ vec2 k=vec2(gl_VertexID&1,(gl_VertexID>>1)&1); p=k; gl_Position=view*vec4(mix(where.x,where.y,k.x)-(k.x>.5?0.:.35*k.y),far,mix(where.z,where.w,k.y),1.); }`

const fragment = `
in vec2 p; out vec4 o;
void main(){ o=vec4(vec3(.043,.039,.055)+vec3(.34,.31,.40)*smoothstep(.0035,.0015,p.x),1.); }`

export class Dark {
  private readonly gl: GL
  private readonly program: Program

  constructor(gl: GL) {
    this.gl = gl
    this.program = program(gl, vertex, fragment)
  }

  ready(): boolean {
    return this.program.ready()
  }

  /** The sheet comes from the right, `far` along the way into the picture. */
  draw(view: Float32Array, lens: Lens, tunnel: number, far: number) {
    const { gl, program: p } = this
    const away = far - lens.eye[1]
    const [left, right] = [lens.x - lens.span * 0.55, lens.x + lens.span * 0.75].map((x) => lens.eye[0] + x * away) as [number, number]
    const edge = right + (left - 1 - right) * ease(tunnel)
    p.use()
    set(gl, p, { view, far, where: [edge, right + 14, lens.eye[2] - 12, lens.eye[2] + 12] })
    gl.disable(gl.CULL_FACE)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
    gl.enable(gl.CULL_FACE)
  }
}
