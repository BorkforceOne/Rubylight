/** The dark in which one picture is followed: a black sheet over everything, and the paper frames of the PC's monitor and
 *  of a handheld, which are only seen by the light of the picture that lies in them. */

import { type GL, type Program, program, sampler, set } from './gl.ts'
import { film } from './light.ts'

const vertex = `
uniform vec4 where; out vec2 q;
void main(){ vec2 k=vec2(gl_VertexID&1,(gl_VertexID>>1)&1)*2.-1.; q=k; gl_Position=vec4(where.xy+k*where.zw,0.,1.); }`

// lengths are in widths of the frame's screen, which is 1 by .5625 with its middle at 0
const fragment = `
in vec2 q; out vec4 o;
uniform sampler2D glow; uniform vec2 half_; uniform float kind, seen, lit; ${film}
const vec3 dark=vec3(.043,.039,.055);
float box(vec2 p,vec2 b,float r){ vec2 d=abs(p)-b+r; return length(max(d,0.))+min(max(d.x,d.y),0.)-r; }
float merge(float a,float b,float k){ float h=clamp(.5+.5*(b-a)/k,0.,1.); return mix(b,a,h)-k*h*(1.-h); }
void main(){
  if(kind<.5){ o=vec4(print(dark).rgb,seen); return; }
  vec2 p=q*half_; float px=fwidth(p.x), glass=box(p,vec2(.5,.28125),.004), d, inlay=1.;
  if(kind<1.5){
    d=box(p,vec2(.526,.30725),.012);
    d=min(d,box(p-vec2(0.,-.345),vec2(.055,.05),.004));
    d=min(d,box(p-vec2(0.,-.398),vec2(.17,.010),.006));
  } else {
    d=box(p,vec2(.690,.318),.12);
    vec2 g=vec2(abs(p.x)-.625,p.y+.060); d=merge(d,box(g,vec2(.105,.335),.10),.09);
    vec2 s=p-vec2(sign(p.x)*.605,p.x<0.?.120:-.055); inlay=min(inlay,abs(length(s)-.052));
    inlay=min(inlay,abs(length(s)-.031));
    vec2 t=p-vec2(-.605,-.085); inlay=min(inlay,abs(min(box(t,vec2(.046,.016),.004),box(t,vec2(.016,.046),.004))));
    vec2 b=p-vec2(.605,.130); b=abs(b); b=b.x>b.y?b:b.yx; inlay=min(inlay,abs(length(b-vec2(.040,0.))-.0165));
  }
  float out_=max(d,-glass), body=1.-smoothstep(-px*.7,px*.7,d);
  vec3 a=texelFetch(glow,ivec2(0),0).rgb, b=texelFetch(glow,ivec2(1,0),0).rgb, c=texelFetch(glow,ivec2(2,0),0).rgb;
  vec3 game=mix(mix(a,b,smoothstep(-.4,.4,p.x)),c,smoothstep(.12,-.2,p.y)); game*=game;
  float away=max(glass,0.);
  vec3 paper=vec3(.87,.84,.78);
  // the picture shines along its frame; what bends away from it gets less
  vec3 light=game*lit*(5.*exp(-away/.055)+1.5*exp(-away/.22));
  light+=seen*vec3(.0115,.0098,.0165);
  float cut=smoothstep(-px*2.2,-px*.6,d);
  vec3 col=film(paper*light*(1.+.9*cut));
  col*=1.-.42*smoothstep(px*1.6,px*.4,inlay);
  // the empty screen: dark glass
  float inside=1.-smoothstep(-px,px,glass);
  col=mix(col,vec3(.047,.043,.060),inside);
  o=vec4(print(mix(dark,col,min(1.,seen+lit))).rgb,body);
}`

/** The part of the drawing a frame needs around its screen, in screen widths. */
const reach = { monitor: [0.56, 0.42], handheld: [0.78, 0.45] } as const

export interface Frame {
  kind: 'monitor' | 'handheld'
  /** The middle of its screen in the window, from the lower left, and the screen's share of the window's width. */
  x: number
  y: number
  wide: number
  /** How well one sees it in the dark, and how brightly the picture lights it. */
  seen: number
  lit: number
}

export class Black {
  private readonly gl: GL
  private readonly program: Program

  constructor(gl: GL) {
    this.gl = gl
    this.program = program(gl, vertex, fragment)
  }

  ready(): boolean {
    return this.program.ready()
  }

  /** `cover`: how much of what is there already disappears. */
  draw(cover: number, frames: Frame[], glow: WebGLTexture, aspect: number) {
    const { gl, program: p } = this
    p.use()
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, glow)
    sampler(gl, p, 'glow', 0)
    gl.disable(gl.CULL_FACE)
    gl.disable(gl.DEPTH_TEST)
    gl.enable(gl.BLEND)
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA)
    set(gl, p, { veil: [0, 1, 0, 0], where: [0, 0, 1, 1], half_: [1, 1], kind: 0, seen: cover, lit: 0 })
    if (cover > 0) gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
    for (const { kind, x, y, wide, seen, lit } of frames) {
      if (seen <= 0 && lit <= 0) continue
      const [w, h] = reach[kind]
      set(gl, p, { where: [x * 2 - 1, y * 2 - 1, w * wide * 2, (h * wide * 2) / aspect], half_: [w, h], kind: kind === 'monitor' ? 1 : 2, seen, lit })
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
    }
    gl.disable(gl.BLEND)
    gl.enable(gl.DEPTH_TEST)
    gl.enable(gl.CULL_FACE)
  }
}
