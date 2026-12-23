/** What light the running game gives: the colours of its upper left, upper right and lower half, three pixels wide.
 *  They follow the picture a little late, so that a room never flickers. */

import { type GL, type Program, program, sampler, set, whole } from './gl.ts'

const fragment = `
uniform sampler2D game; uniform float level, share; out vec4 o;
vec3 tap(float x,float y){ return pow(textureLod(game,vec2(x,y),level).rgb,vec3(2.2)); }
void main(){
  int part=int(gl_FragCoord.x);
  vec3 c=part==0?tap(.12,.62)+tap(.36,.62)+tap(.12,.87)+tap(.36,.87)
        :part==1?tap(.64,.62)+tap(.88,.62)+tap(.64,.87)+tap(.88,.87)
        :tap(.14,.15)+tap(.38,.34)+tap(.62,.15)+tap(.86,.34);
  // the sunset is pinker than white paper should turn: a little less green, much less blue
  c*=.25*vec3(1.,.80,.42);
  o=vec4(sqrt(min(c,1.)),share);
}`

export class Glow {
  readonly texture: WebGLTexture
  private readonly gl: GL
  private readonly program: Program
  private readonly frame: WebGLFramebuffer
  private fresh = true

  constructor(gl: GL) {
    this.gl = gl
    this.program = program(gl, whole, fragment)
    this.texture = gl.createTexture()
    gl.bindTexture(gl.TEXTURE_2D, this.texture)
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, 3, 1)
    for (const way of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, way, gl.NEAREST)
    this.frame = gl.createFramebuffer()
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.frame)
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.texture, 0)
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
  }

  ready(): boolean {
    return this.program.ready()
  }

  /** Looks at the game's picture, which is `wide` pixels wide. */
  take(game: WebGLTexture, wide: number, dt: number) {
    const { gl, program: p } = this
    p.use()
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, game)
    sampler(gl, p, 'game', 0)
    set(gl, p, { level: Math.max(0, Math.floor(Math.log2(wide / 6))), share: this.fresh ? 1 : 1 - Math.exp(-dt / 0.18) })
    this.fresh = false
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.frame)
    gl.viewport(0, 0, 3, 1)
    gl.disable(gl.DEPTH_TEST)
    gl.disable(gl.CULL_FACE)
    gl.enable(gl.BLEND)
    gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ZERO)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    gl.disable(gl.BLEND)
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
  }
}
