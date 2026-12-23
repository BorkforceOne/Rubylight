/** Draws the folding sheet: the running game on one side, ruby on the other, with a light line along every fold. */

import { type Panel, fold } from './fold.ts'
import { type GL, type Program, buffer, program, sampler, set } from './gl.ts'
import { film } from './light.ts'
import { type Vec3, add, cross, scale, sub, unit } from './math.ts'

const vertex = `
layout(location=0) in vec3 corner; layout(location=1) in vec3 facing; layout(location=2) in vec3 rim; layout(location=3) in vec2 spot; layout(location=4) in vec2 look;
uniform mat4 view;
out vec3 p; out vec3 edge; out vec2 uv; flat out vec3 n; flat out vec2 own;
void main(){ p=corner; n=facing; edge=rim; uv=spot; own=look; gl_Position=view*vec4(p,1.); }`

const fragment = `
in vec3 p; in vec3 edge; in vec2 uv; flat in vec3 n; flat in vec2 own; out vec4 o;
uniform sampler2D game; uniform vec3 eye; uniform float crease;
${film}
const vec3 light=vec3(.965,.260,.376), body=vec3(.808,.118,.286), shade=vec3(.420,.042,.140), dark=vec3(.043,.039,.055);
void main(){
  vec3 v=normalize(eye-p), m=normalize(n); bool front=dot(m,v)>0.; if(!front) m=-m;
  float lit=dot(m,normalize(vec3(-.35,-.75,.62)));
  vec3 w=fwidth(edge); float line=1.-min(min(smoothstep(0.,w.x*1.5,edge.x),smoothstep(0.,w.y*1.5,edge.y)),smoothstep(0.,w.z*1.5,edge.z));
  vec3 c;
  if(front){ c=texture(game,vec2(uv.x,1.-uv.y)).rgb; c*=mix(1.,.50+.55*smoothstep(-.3,.9,lit),crease); c=mix(c,vec3(1.,.93,.86),line*.42*crease); }
  else { c=mix(shade,body,smoothstep(-.40,.42,lit)); c=mix(c,light,smoothstep(.50,.96,lit)); c=mix(c,vec3(1.,.55,.63),line*.45); }
  vec3 paper=mix(vec3(.36,.33,.40),vec3(.96,.93,.89),smoothstep(-.35,.95,lit)); paper=mix(paper,vec3(1.),line*.5);
  c=mix(dark,mix(c,paper,own.x),own.y);
  o=print(c);
}`

const most = 260
const row = 13

/** A place in the world for the whole flat sheet. The directions are those of the picture: right, down, and towards the viewer. */
export interface Lying {
  at: Vec3
  right: Vec3
  down: Vec3
  out: Vec3
  /** Width of the flat sheet, in metres. */
  wide: number
}

/** One panel on a way of its own: it is drawn where it would be if the whole sheet lay there. */
export interface Loose extends Lying {
  panel: Panel
  /** 0 a part of the picture, 1 blank paper. */
  white: number
  /** 1 to be seen, 0 gone into the dark. */
  seen: number
}

/** Where the sheet is and how it is folded. */
export interface Pose extends Lying {
  corners: number
  ridge: number
  ears: number
  /** The panels one by one, when they aren't together. */
  loose?: Loose[]
}

export class Sheet {
  private readonly gl: GL
  private readonly program: Program
  private readonly array: WebGLVertexArrayObject
  private readonly buffer: WebGLBuffer
  private readonly data = new Float32Array(most * row)

  constructor(gl: GL) {
    this.gl = gl
    this.program = program(gl, vertex, fragment)
    this.array = gl.createVertexArray()
    gl.bindVertexArray(this.array)
    const stride = row * 4
    this.buffer = buffer(gl, this.data.byteLength, [
      { spot: 0, size: 3, type: gl.FLOAT, stride },
      { spot: 1, size: 3, type: gl.FLOAT, stride, offset: 12 },
      { spot: 2, size: 3, type: gl.FLOAT, stride, offset: 24 },
      { spot: 3, size: 2, type: gl.FLOAT, stride, offset: 36 },
      { spot: 4, size: 2, type: gl.FLOAT, stride, offset: 44 },
    ], gl.DYNAMIC_DRAW)
    gl.bindVertexArray(null)
  }

  ready(): boolean {
    return this.program.ready()
  }

  draw(view: Float32Array, eye: Vec3, pose: Pose, game: WebGLTexture, veil: readonly number[]) {
    const { gl, program: p } = this
    const count = this.fill(pose.loose ?? fold(pose.corners, pose.ridge, pose.ears).map((panel) => ({ ...pose, panel, white: 0, seen: 1 })))
    p.use()
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, game)
    sampler(gl, p, 'game', 0)
    set(gl, p, { view, eye, crease: Math.min(1, (pose.corners + pose.ears) * 0.8), veil })
    gl.bindVertexArray(this.array)
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer)
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.data.subarray(0, count * row))
    gl.disable(gl.CULL_FACE)
    gl.drawArrays(gl.TRIANGLES, 0, count)
    gl.enable(gl.CULL_FACE)
    gl.bindVertexArray(null)
  }

  /** Triangles of every panel; `rim` counts down to 0 at the panel's own edges and stays above it inside. */
  private fill(pieces: Loose[]): number {
    const { data } = this
    let n = 0
    for (const { panel, at, right, down, out, wide, white, seen } of pieces) {
      const { uv } = panel
      const s = wide / 16
      const points = panel.at.map(([x, y, z]) => add(at, add(add(scale(right, x * s), scale(down, (y - 4.5) * s)), scale(out, z * s))))
      let turned = 0
      for (let i = 0; i < uv.length; i++) {
        const [a, b] = [uv[i], uv[(i + 1) % uv.length]] as [[number, number], [number, number]]
        turned += a[0] * b[1] * 0.5625 - b[0] * a[1] * 0.5625
      }
      // the side the picture is on; right, down and out are a left-handed trio, hence the minus
      let normal: Vec3 = [0, 0, 0]
      for (let i = 1; i < points.length - 1; i++) normal = add(normal, cross(sub(points[i] as Vec3, points[0] as Vec3), sub(points[i + 1] as Vec3, points[0] as Vec3)))
      const facing = scale(unit(normal), -(Math.sign(turned) || 1))
      for (let i = 1; i < points.length - 1 && n + 3 <= most; i++) {
        const [first, last] = [i === 1, i === points.length - 2]
        for (const [k, j] of ([[0, 0], [1, i], [2, i + 1]] as const)) {
          // corner 0 lies opposite the outer edge i to i+1; the other two edges are outer ones only at the ends of the fan
          data.set([...(points[j] as Vec3), ...facing, k === 0 ? 1 : 0, k === 1 || !last ? 1 : 0, k === 2 || !first ? 1 : 0, ...(uv[j] as [number, number]), white, seen], n * row)
          n++
        }
      }
    }
    return n
  }
}
