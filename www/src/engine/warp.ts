/** Frame Warp on a picture of this page: the finished picture is turned by what the hands have done since it was taken.
 *  The strip that comes in at the edge is filled and darkened by the app's own formula (frameWarpEdgeV2 in
 *  client/app/src/main/assets/shaders/warp.frag), and a picture moves no further than the app lets it. */

import type { Camera } from './game.ts'
import { type GL, type Program, program, sampler, set } from './gl.ts'
import { type Vec3, clamp, dot } from './math.ts'

/** The furthest the app moves a picture, as a share of its width, and how dark the strip gets (nightjar_core::frame_warp_v2). */
const furthest = 0.15
const dark = 90 / 255

/** Three rows of three, written down column by column as WebGL wants them. */
type Matrix = readonly number[]
const times = (a: Matrix, b: Matrix): Matrix => [0, 1, 2].flatMap((c) => [0, 1, 2].map((r) => [0, 1, 2].reduce((sum, i) => sum + (a[i * 3 + r] ?? 0) * (b[c * 3 + i] ?? 0), 0)))

/** For every place in the window of a camera turned `angle` further to the right: where the picture already taken shows the
 *  same thing. Both run from -1 to 1. A camera that only turns sees nothing from another side, so this is exact. */
export function turn({ right, up, ahead, reach: [wide, high], shift }: Camera, angle: number): Matrix {
  const [c, s] = [Math.cos(angle), Math.sin(angle)]
  const turned = ([x, y, z]: Vec3): Vec3 => [x * c + y * s, y * c - x * s, z]
  const [r, u, f] = [turned(right), turned(up), turned(ahead)]
  const middle: Matrix = [
    dot(r, right), (dot(r, up) * wide) / high, dot(r, ahead) * wide,
    (dot(u, right) * high) / wide, dot(u, up), dot(u, ahead) * high,
    dot(f, right) / wide, dot(f, up) / high, dot(f, ahead),
  ]
  // straight ahead isn't in the middle of the window
  return times(times([1, 0, 0, 0, 1, 0, shift, 0, 1], middle), [1, 0, 0, 0, 1, 0, -shift, 0, 1])
}

/** A turn no wider than the app draws. */
export function within({ reach }: Camera, angle: number): number {
  const most = Math.atan(2 * furthest * reach[0])
  return clamp(angle, -most, most)
}

const vertex = `
out vec2 uv; void main(){ vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2); uv=p; gl_Position=vec4(p*2.-1.,0.,1.); }`

const fragment = `
in vec2 uv; out vec4 o; uniform sampler2D picture; uniform mat3 turned; uniform float from, line;
void main(){
  vec2 p=uv; float fade=1.; vec3 c;
  if(uv.x>=from){
    vec3 q=turned*vec3(uv*2.-1.,1.); p=q.xy/max(q.z,.25)*.5+.5;
    vec2 outside=max(-p,p-1.); float far=max(outside.x,outside.y);
    fade=1.-${dark.toFixed(4)}*smoothstep(0.,.08,far);
    p=clamp(mix(p,mix(-p*.25,1.-(p-1.)*.25,greaterThan(p,vec2(1.))),greaterThan(outside,vec2(0.))),0.,1.);
    c=texture(picture,p).rgb;
    if(far>0.){ vec2 along=outside.x>=outside.y?vec2(0.,.0025):vec2(.0025,0.); c=c*.5+(texture(picture,clamp(p-along,0.,1.)).rgb+texture(picture,clamp(p+along,0.,1.)).rgb)*.25; }
  } else c=texture(picture,p).rgb;
  c*=fade;
  // the seam between the two halves
  if(line>0.&&abs(uv.x-from)<line) c=mix(c,vec3(1.),.75);
  o=vec4(c,1.);
}`

/** Puts a picture into the window, as it is or turned. */
export class Pane {
  private readonly gl: GL
  private readonly program: Program

  constructor(gl: GL) {
    this.gl = gl
    this.program = program(gl, vertex, fragment)
  }

  ready(): boolean {
    return this.program.ready()
  }

  /** `from` is where the turned part begins, 0 at the left edge and 1 at the right one, where nothing is turned. */
  draw(picture: WebGLTexture, turned: Matrix, from: number, width: number, height: number) {
    const { gl, program: p } = this
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
    gl.viewport(0, 0, width, height)
    gl.disable(gl.DEPTH_TEST)
    gl.disable(gl.BLEND)
    p.use()
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, picture)
    sampler(gl, p, 'picture', 0)
    set(gl, p, { from, line: from > 0 && from < 1 ? 0.75 / width : 0 })
    if (p.at['turned']) gl.uniformMatrix3fv(p.at['turned'], false, turned)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
  }
}
