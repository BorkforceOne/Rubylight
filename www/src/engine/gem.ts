/** The ruby in the PC: sixteen flat, polished facets. It is the only glossy thing in a world of paper. */

import { type GL, type Program, buffer, program, set } from './gl.ts'
import { film } from './light.ts'
import { type Vec3, cross, scale, sub, unit } from './math.ts'

const vertex = `
layout(location=0) in vec3 corner; layout(location=1) in vec3 facing; layout(location=2) in vec3 rim;
uniform mat4 view; uniform vec3 middle, shift; uniform float turn;
out vec3 at; out vec3 edge; flat out vec3 n;
void main(){
  float c=cos(turn),s=sin(turn); mat3 r=mat3(c,s,0.,-s,c,0.,0.,0.,1.);
  at=middle+shift+r*corner; n=r*facing; edge=rim; gl_Position=view*vec4(at,1.);
}`

const fragment = `
in vec3 at; in vec3 edge; flat in vec3 n; out vec4 o;
uniform vec3 eye; uniform float glow, day;
${film}
const vec3 light=vec3(.93,.115,.12), body=vec3(.61,.012,.066), shade=vec3(.215,.004,.026);
void main(){
  vec3 v=normalize(eye-at), m=normalize(n);
  float lit=dot(m,normalize(vec3(-.42,-.62,.66)));
  vec3 c=mix(shade,body,smoothstep(-.35,.30,lit)); c=mix(c,light,smoothstep(.45,.95,lit));
  // through the stone one sees its far facets, a little differently from every place
  vec3 in_=refract(-v,m,.57); float far=dot(in_,vec3(7.3,4.1,9.7));
  float flash=abs(fract(far+m.x*2.1+m.z*3.7)-.5)*2.;
  c*=.72+.62*smoothstep(.35,.95,flash);
  // a window of light on the polish
  vec3 r=reflect(-v,m); c+=mix(vec3(.55,.60,.95),vec3(1.),day)*smoothstep(.80,.97,dot(r,normalize(vec3(-.30,-.50,.81))))*.30;
  c*=mix(glow,1.05,day*.8);
  vec3 w=fwidth(edge); float line=1.-min(min(smoothstep(0.,w.x*1.3,edge.x),smoothstep(0.,w.y*1.3,edge.y)),smoothstep(0.,w.z*1.3,edge.z));
  c=mix(c,light*1.25*glow,line*.38);
  o=print(film(c*1.15));
}`

export class Gem {
  private readonly gl: GL
  private readonly program: Program
  private readonly array: WebGLVertexArrayObject
  private readonly middle: Vec3

  constructor(gl: GL, points: Vec3[]) {
    this.gl = gl
    this.program = program(gl, vertex, fragment)
    const [top, bottom] = [points[0] as Vec3, points[9] as Vec3]
    this.middle = scale([top[0] + bottom[0], top[1] + bottom[1], top[2] + bottom[2]], 0.5)
    const p = points.map((q) => sub(q, this.middle))
    const rows: number[] = []
    for (let i = 0; i < 8; i++) {
      const [a, b] = [p[1 + i] as Vec3, p[1 + ((i + 1) % 8)] as Vec3]
      for (const three of [[p[0], a, b], [p[9], b, a]] as [Vec3, Vec3, Vec3][]) {
        let n = unit(cross(sub(three[1], three[0]), sub(three[2], three[0])))
        if (n[0] * a[0] + n[1] * a[1] + n[2] * (three[0] as Vec3)[2] < 0) n = scale(n, -1)
        three.forEach((q, k) => rows.push(...q, ...n, ...([0, 1, 2].map((j) => (j === k ? 1 : 0)) as [number, number, number])))
      }
    }
    this.array = gl.createVertexArray()
    gl.bindVertexArray(this.array)
    buffer(gl, new Float32Array(rows), [0, 1, 2].map((spot) => ({ spot, size: 3, type: gl.FLOAT, stride: 36, offset: spot * 12 })))
    gl.bindVertexArray(null)
  }

  ready(): boolean {
    return this.program.ready()
  }

  draw(view: Float32Array, eye: Vec3, look: { glow: number; day: number; turn: number; veil: readonly number[] }, shift: number) {
    const { gl, program: p } = this
    p.use()
    set(gl, p, { view, eye, middle: this.middle, shift: [shift, 0, 0], ...look })
    gl.bindVertexArray(this.array)
    gl.disable(gl.CULL_FACE)
    gl.drawArrays(gl.TRIANGLES, 0, 48)
    gl.enable(gl.CULL_FACE)
    gl.bindVertexArray(null)
  }
}
