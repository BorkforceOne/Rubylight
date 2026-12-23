/** Draws the racing game into a picture of its own, which every screen in the paper house can show. */

import { type Drive, bend, climb, edge, heading } from './drive.ts'
import { type GL, type Program, buffer, program, set } from './gl.ts'
import { type Vec3, clamp, dice, follow, multiply, unit } from './math.ts'

/** The evening everything in the game is lit by; `sky(d)` is also what the car's paint mirrors. */
const evening = `
uniform float sunAt, clock;
float hash(vec2 q){ return fract(sin(dot(q,vec2(127.1,311.7)))*43758.5453); }
float cloth(vec2 q){ vec2 i=floor(q),f=q-i; f=f*f*(3.-2.*f); return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y); }
float turn(vec3 d){ float a=atan(d.x,d.y)-sunAt; return a-6.2831853*floor(a/6.2831853+.5); }
const vec3 low=vec3(1.0,.36,.17), warm=vec3(1.25,.60,.20), rose=vec3(.60,.10,.18), high=vec3(.055,.022,.13);
vec3 horizon(float a){ return mix(low*.82,warm,exp(-a*a*2.2)); }
vec3 air(vec3 d){
  float h=max(d.z,0.),a=turn(d);
  vec3 c=mix(horizon(a),rose,smoothstep(.0,.23,h-.05*exp(-a*a*3.)));
  return mix(c,high,smoothstep(.13,.60,h));
}
// s: how far from the middle of the sun, in radians
vec3 sky(vec3 d,vec2 s){
  vec3 c=air(d); float a=turn(d),h=d.z;
  // long thin clouds, lit from below
  float k=cloth(vec2(a*3.2+clock*.004,h*24.))*.6+cloth(vec2(a*9.-clock*.006,h*52.))*.4;
  float band=smoothstep(.50,.78,k)*smoothstep(.02,.09,h)*smoothstep(.44,.15,h);
  c=mix(c,mix(vec3(1.35,.42,.20),vec3(.42,.10,.24),smoothstep(.06,.34,h)),band*.62);
  // the sun, low and very large
  float r=length(s); float y=s.y+.118;
  c+=vec3(1.0,.42,.12)*(exp(-r*5.2)*.95+exp(-r*17.)*.8);
  float line=.5+.5*sin((y-.02)*330.); float cut=smoothstep(.118,.02,y)*.75;
  float disc=smoothstep(.1125,.1095,r)*(1.-cut*smoothstep(.45,.62,line));
  c=mix(c,mix(vec3(2.3,.88,.26),vec3(2.7,1.75,.80),smoothstep(.02,.21,y)),disc);
  return c;
}
vec3 show(vec3 c){ c=c*1.06; c=1.-exp(-c*1.18); c=pow(c,vec3(1./2.2)); return mix(vec3(dot(c,vec3(.3,.59,.11))),c,1.13); }
`

const backdropVertex = `
uniform mat4 back; out vec3 d;
void main(){ vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2)*2.-1.; vec4 q=back*vec4(p,1.,1.); d=q.xyz/q.w; gl_Position=vec4(p,.99999,1.); }`

const backdropFragment = `
in vec3 d; out vec4 o; uniform float above; uniform vec3 right, up, ahead, sunWay; ${evening}
// mountains folded from paper: straight ridges, one side in the light
vec2 range(float a,float n,float seed){ float x=a*n+seed,i=floor(x),f=x-i; float p=hash(vec2(i,seed)),q=hash(vec2(i+1.,seed)); p=mix(p,.15,mod(i,2.)); q=mix(q,.15,mod(i+1.,2.)); return vec2(mix(p,q,f),q-p); }
void main(){
  vec3 v=normalize(d); float a=turn(v),h=v.z; vec3 c;
  if(h>-.0005){
    vec2 here=vec2(dot(d,right),dot(d,up))/dot(d,ahead),there=vec2(dot(sunWay,right),dot(sunWay,up))/max(dot(sunWay,ahead),.05);
    c=sky(v,dot(sunWay,ahead)>.05?here-there:vec2(9.));
    for(int i=0;i<3;i++){
      float k=float(i); vec2 one=range(a,2.6+k*1.7,3.+k*9.1),two=range(a,8.+k*4.,17.+k*5.3);
      float top=(.135-.036*k)*one.x+.026*two.x+.006-.03*exp(-a*a*9.)*(2.-k);
      float w=fwidth(h)+.0002; float m=smoothstep(top+w,top-w,h);
      float side=clamp((one.y+two.y*.45)*sign(a)*1.6+.45,0.,1.);
      vec3 body=mix(vec3(.17,.040,.115),vec3(.042,.012,.060),k*.5);
      body+=vec3(.55,.15,.08)*side*exp(-abs(a)*.9)*(.42-.10*k);
      body=mix(body,horizon(a)*.55,(.46-.14*k)*smoothstep(top,0.,h));
      c=mix(c,body,m);
    }
  } else {
    // the sea far below, and the sun's road on it
    float t=above/max(-h,.002); vec2 p=v.xy*t;
    vec3 up=normalize(vec3(v.xy,-h)); float fr=pow(1.-min(-h*2.6,1.),3.);
    c=mix(vec3(.030,.012,.050),air(vec3(up.xy,.03))*.62,fr*.75+.10);
    vec2 q=vec2(a*t*.10,log(t)*13.); float glint=cloth(q*vec2(1.3,1.)+vec2(0.,clock*1.3))*cloth(q*vec2(3.1,2.2)-vec2(clock*.4,clock*.7));
    float way=exp(-a*a*(26.+90.*min(-h*3.,1.)));
    c+=vec3(2.4,.95,.32)*way*(smoothstep(.22,.50,glint)*1.15+.16);
    c+=vec3(.55,.20,.14)*smoothstep(.40,.62,glint)*.20*fr;
    c=mix(c,horizon(a)*.80,smoothstep(.030,.0,-h)*.75);
  }
  o=vec4(show(c),1.);
}`

const groundVertex = `
layout(location=0) in vec3 at; layout(location=1) in vec3 spot;
uniform mat4 view; out vec3 p; out vec2 u; flat out float kind;
void main(){ p=at; u=spot.xy; kind=spot.z; gl_Position=view*vec4(at,1.); }`

const groundFragment = `
in vec3 p; in vec2 u; flat in float kind; out vec4 o; uniform vec3 eye, sun, tail, front; uniform float glow; ${evening}
float stripe(float x,float w){ float f=fwidth(x)*.75; return smoothstep(w+f,w-f,abs(x)); }
void main(){
  vec3 way=p-eye; float far=length(way); vec3 v=way/far; float a=turn(v);
  vec3 n=normalize(cross(dFdx(p),dFdy(p))); if(dot(n,v)>0.) n=-n;
  float x=u.x,s=u.y; vec3 c;
  if(kind>1.5){                                     // guard rail
    float fold=abs(fract(x)-.5)*2.; c=vec3(.10,.06,.11)+air(reflect(v,normalize(n+vec3(0,0,(fold-.5)*1.3))))*.55;
  } else if(kind>.5){                               // rock and grass
    vec2 cell=floor(vec2(x*.22+s*.031,s*.115)); float tone=hash(cell);
    float lit=max(dot(n,sun),0.);
    c=mix(vec3(.060,.022,.066),vec3(.098,.044,.070),tone)*(1.+.5*n.z)+vec3(.95,.30,.12)*lit*(.13+.07*tone);
    c+=vec3(.30,.09,.08)*pow(1.-abs(dot(n,v)),4.)*.25;
  } else {                                          // asphalt
    float ax=abs(x); float rough=cloth(vec2(x*7.,s*1.3))*.5+cloth(vec2(x*23.,s*5.))*.5;
    c=vec3(.030,.020,.042)*(.8+.45*rough);
    float worn=exp(-pow(abs(abs(x-3.7*floor(x/3.7+.5))-.86),2.)*7.); c*=1.-.22*worn;
    float dash=step(fract(s/12.),.42)*stripe(ax-1.85,.075); float side=stripe(ax-${edge.toFixed(2)},.085);
    float flat_=1.-min(-v.z*4.5,1.);
    vec3 mirror=air(normalize(vec3(v.xy,abs(v.z)+.045)));
    c+=mirror*pow(flat_,2.6)*(.30+.24*rough);       // the evening on the road
    c+=vec3(1.9,.70,.24)*exp(-a*a*30.)*pow(flat_,1.6)*(.30+.55*rough);
    c=mix(c,vec3(.62,.44,.42)+mirror*.25,max(dash,side)*(.72+.28*rough));
    c=mix(c,vec3(.050,.026,.052)*(.7+.6*rough),smoothstep(5.85,6.05,ax));
    // the car's own shadow and its red light
    vec2 q=p.xy-tail.xy; vec2 dir=normalize(front.xy-tail.xy); vec2 r=vec2(dot(q,vec2(dir.y,-dir.x)),dot(q,dir));
    float shade=smoothstep(1.28,.62,abs(r.x))*smoothstep(-.55,.25,r.y)*smoothstep(5.0,4.1,r.y); c*=1.-.90*shade;
    c+=vec3(1.05,.018,.050)*glow*exp(-r.x*r.x*.75)*exp(-max(-r.y-.15,0.)*.85)*smoothstep(.35,-.35,r.y)*(.55+.45*rough);
  }
  float haze=1.-exp(-max(far-18.,0.)*.0046); c=mix(c,horizon(a)*mix(.55,.86,exp(-a*a*2.)),haze*.88);
  o=vec4(show(c),1.);
}`

const thingVertex = `
layout(location=0) in vec4 corner; layout(location=1) in vec4 where; layout(location=2) in vec4 look;
uniform mat4 view; out vec3 p; out float shade; flat out float tone;
void main(){ float c=cos(look.x),s=sin(look.x); vec3 q=corner.xyz*vec3(look.yy,look.z); p=where.xyz+vec3(c*q.x-s*q.y,s*q.x+c*q.y,q.z); shade=corner.w; tone=look.w; gl_Position=view*vec4(p,1.); }`

const thingFragment = `
in vec3 p; in float shade; flat in float tone; out vec4 o; uniform vec3 eye, sun; ${evening}
void main(){
  vec3 way=p-eye; float far=length(way); vec3 v=way/far; float a=turn(v);
  vec3 n=normalize(cross(dFdx(p),dFdy(p))); if(dot(n,v)>0.) n=-n; vec3 c;
  if(tone>1.5) c=mix(vec3(.05,.03,.05),vec3(2.2,.55,.22),shade);
  else { float lit=max(dot(n,sun),0.); c=mix(vec3(.020,.016,.040),vec3(.036,.030,.052),tone)*(.6+.7*shade)+vec3(.85,.26,.12)*lit*(.16+.14*shade); c+=horizon(a)*pow(1.-abs(dot(n,v)),3.)*.13; }
  float haze=1.-exp(-max(far-18.,0.)*.0046); c=mix(c,horizon(a)*mix(.55,.86,exp(-a*a*2.)),haze*.88);
  o=vec4(show(c),1.);
}`

const carVertex = `
layout(location=0) in vec3 corner; layout(location=1) in float material; layout(location=2) in vec3 facing;
uniform mat4 view, model; out vec3 p; flat out vec3 n; flat out int kind; out vec3 own;
void main(){ own=corner*4.0959375; p=(model*vec4(own,1.)).xyz; n=normalize(mat3(model)*facing); kind=int(material+.5); gl_Position=view*vec4(p,1.); }`

const carFragment = `
in vec3 p; flat in vec3 n; flat in int kind; in vec3 own; out vec4 o; uniform vec3 eye, sun, paint; uniform float brake, mine; ${evening}
void main(){
  vec3 way=p-eye; float far=length(way); vec3 v=way/far; float a=turn(v);
  vec3 r=reflect(v,n); vec3 m=normalize(r+vec3(0,0,.02)); vec3 seen=r.z>0.?sky(m,vec2(turn(m),m.z-.118)):vec3(.030,.018,.040);
  float fr=pow(1.-max(dot(-v,n),0.),4.); float lit=max(dot(n,sun),0.); vec3 c;
  if(kind==0) c=paint*(.35+.65*max(n.z,0.)+1.5*lit)+seen*(.075+.60*fr);
  else if(kind==1) c=vec3(.006,.005,.012)+seen*(.17+.75*fr);
  else if(kind==2) c=vec3(.012,.009,.016)*(1.+n.z)+seen*.05*(.3+fr);
  else if(kind==3){ float mid=1.-smoothstep(.0,.040,abs(own.z-.705)); c=mix(vec3(1.7,.02,.07),vec3(3.4,.62,.55),mid*.55)*(mine>.5?1.35:.8)*(1.+.9*brake); }
  else if(kind==4) c=vec3(.16,.13,.17)*(.4+lit)+seen*.42;
  else if(kind==5) c=vec3(.36,.30,.34)*(.5+.5*lit);
  else if(kind==6) c=vec3(1.4,1.25,1.0);
  else c=vec3(.007,.006,.010)*(1.+n.z);
  float haze=1.-exp(-max(far-18.,0.)*.0046); c=mix(c,horizon(a)*mix(.55,.86,exp(-a*a*2.)),haze*.88*(kind==3?.35:1.));
  o=vec4(show(c),1.);
}`

const glowVertex = `
layout(location=0) in vec4 lamp; uniform mat4 view; uniform vec2 size; out vec2 q; flat out float power;
void main(){ vec2 k=vec2(gl_VertexID&1,(gl_VertexID>>1)&1)*2.-1.; q=k; vec4 c=view*vec4(lamp.xyz,1.); c.xy+=k*size*lamp.w; c.z-=.01*c.w; power=lamp.w; gl_Position=c; }`

const glowFragment = `
in vec2 q; flat in float power; out vec4 o;
void main(){ float r=length(q); float g=max(0.,1.-r); o=vec4(vec3(1.,.08,.15)*g*g*(.10+.42*g*g*g),0.); }`

/** Across the road, from the cliff on the left to the hillside on the right: where, how high, how rough. */
const columns = [
  [-46, -44, 5], [-15, -13, 2.5], [-8.6, -1.4, 0.35], [-7.2, 0, 0], [-6.05, 0, 0], [0, 0, 0], [6.05, 0, 0], [7.2, 0.02, 0], [9.4, 0.75, 0.4], [16, 3.2, 1.6], [33, 10.5, 4.4], [80, 30, 11],
] as const
const rows = 104
/** Vertices per row: the ground, then two for the rail. */
const wide = columns.length + 2

/** The camera a picture was taken with. */
export interface Camera {
  right: Vec3
  up: Vec3
  ahead: Vec3
  /** How far the picture reaches to the side and up, at a distance of 1. */
  reach: readonly [number, number]
  /** Where straight ahead is in the picture, from -1 at its left edge to 1. */
  shift: number
}

/** The picture the game is drawn into, and the smoother one it is drawn in first. */
function sheet(gl: GL, width: number, height: number, samples: number) {
  const texture = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texStorage2D(gl.TEXTURE_2D, Math.floor(Math.log2(Math.max(width, height))) + 1, gl.RGBA8, width, height)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  const frame = gl.createFramebuffer()
  gl.bindFramebuffer(gl.FRAMEBUFFER, frame)
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0)
  const smooth = gl.createFramebuffer()
  gl.bindFramebuffer(gl.FRAMEBUFFER, smooth)
  const most = Math.min(samples, gl.getParameter(gl.MAX_SAMPLES) as number)
  const parts = ([[gl.RGBA8, gl.COLOR_ATTACHMENT0], [gl.DEPTH_COMPONENT24, gl.DEPTH_ATTACHMENT]] as const).map(([format, spot]) => {
    const part = gl.createRenderbuffer()
    gl.bindRenderbuffer(gl.RENDERBUFFER, part)
    gl.renderbufferStorageMultisample(gl.RENDERBUFFER, most, format, width, height)
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, spot, gl.RENDERBUFFER, part)
    return part
  })
  gl.bindFramebuffer(gl.FRAMEBUFFER, null)
  const drop = () => {
    gl.deleteTexture(texture)
    gl.deleteFramebuffer(frame)
    gl.deleteFramebuffer(smooth)
    for (const part of parts) gl.deleteRenderbuffer(part)
  }
  return { texture, frame, smooth, width, height, drop }
}

export class Game {
  camera: Camera = { right: [1, 0, 0], up: [0, 0, 1], ahead: [0, 1, 0], reach: [1, 0.6], shift: 0 }
  private readonly gl: GL
  private readonly samples: number
  private sheet: ReturnType<typeof sheet>
  private readonly programs: Record<'backdrop' | 'ground' | 'thing' | 'car' | 'glow', Program>
  private readonly ground: { array: WebGLVertexArrayObject; data: Float32Array; buffer: WebGLBuffer; count: number }
  private readonly things: { array: WebGLVertexArrayObject; data: Float32Array; buffer: WebGLBuffer; pine: number; post: number }
  private readonly car: { array: WebGLVertexArrayObject; count: number }
  private readonly lamps: { array: WebGLVertexArrayObject; data: Float32Array; buffer: WebGLBuffer }
  private readonly path: { s: number; at: Vec3; way: number }[] = Array.from({ length: rows }, () => ({ s: 0, at: [0, 0, 0], way: 0 }))
  private cameraX: number | null = null
  private clock = 0

  constructor(gl: GL, model: ArrayBuffer, width: number, height: number, samples: number) {
    this.gl = gl
    this.samples = samples
    this.programs = {
      backdrop: program(gl, backdropVertex, backdropFragment),
      ground: program(gl, groundVertex, groundFragment),
      thing: program(gl, thingVertex, thingFragment),
      car: program(gl, carVertex, carFragment),
      glow: program(gl, glowVertex, glowFragment),
    }
    this.sheet = sheet(gl, width, height, samples)

    this.ground = this.makeGround()
    this.things = this.makeThings()
    const car = gl.createVertexArray()
    gl.bindVertexArray(car)
    buffer(gl, model, [
      { spot: 0, size: 3, type: gl.SHORT, scaled: true, stride: 12, offset: 0 },
      { spot: 1, size: 1, type: gl.UNSIGNED_BYTE, stride: 12, offset: 6 },
      { spot: 2, size: 3, type: gl.BYTE, scaled: true, stride: 12, offset: 7 },
    ])
    this.car = { array: car, count: model.byteLength / 12 }
    const lamps = gl.createVertexArray()
    gl.bindVertexArray(lamps)
    const data = new Float32Array(4 * 24)
    this.lamps = { array: lamps, data, buffer: buffer(gl, data.byteLength, [{ spot: 0, size: 4, type: gl.FLOAT, every: 1 }], gl.DYNAMIC_DRAW) }
    gl.bindVertexArray(null)
  }

  /** The picture itself. It is another one after `size`. */
  get texture(): WebGLTexture {
    return this.sheet.texture
  }
  get width(): number {
    return this.sheet.width
  }
  get height(): number {
    return this.sheet.height
  }

  size(width: number, height: number) {
    if (width === this.width && height === this.height) return
    this.sheet.drop()
    this.sheet = sheet(this.gl, width, height, this.samples)
  }

  ready(): boolean {
    return Object.values(this.programs).every((p) => p.ready())
  }

  private makeGround() {
    const { gl } = this
    const array = gl.createVertexArray()
    gl.bindVertexArray(array)
    const data = new Float32Array(rows * wide * 6)
    const b = buffer(gl, data.byteLength, [
      { spot: 0, size: 3, type: gl.FLOAT, stride: 24 },
      { spot: 1, size: 3, type: gl.FLOAT, stride: 24, offset: 12 },
    ], gl.DYNAMIC_DRAW)
    const order: number[] = []
    for (let r = 0; r < rows - 1; r++) {
      for (let c = 0; c < wide - 1; c++) {
        if (c === columns.length - 1) continue // nothing between the hillside and the rail
        const i = r * wide + c
        // the last corner of a triangle says what it is made of; both take the strip's left column
        order.push(i + wide, i + 1, i, i + 1, i + wide + 1, i + wide)
      }
    }
    const e = gl.createBuffer()
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, e)
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(order), gl.STATIC_DRAW)
    return { array, data, buffer: b, count: order.length }
  }

  private makeThings() {
    const { gl } = this
    const shape: number[] = []
    // a pine: three paper cones, darker towards the bottom
    const sides = 7
    for (const [base, top, radius, tone] of [[0.12, 0.52, 0.30, 0.25], [0.36, 0.76, 0.225, 0.55], [0.60, 1, 0.15, 0.9]] as const) {
      for (let i = 0; i < sides; i++) {
        const a = (i / sides) * Math.PI * 2
        const b = ((i + 1) / sides) * Math.PI * 2
        shape.push(Math.cos(a) * radius, Math.sin(a) * radius, base, tone * 0.4, Math.cos(b) * radius, Math.sin(b) * radius, base, tone * 0.4, 0, 0, top, tone)
      }
    }
    const pine = shape.length / 4
    // a post of the rail with its reflector on top
    const box = (x: number, y: number, low: number, high: number, tone: number) => {
      const c = [[-x, -y], [x, -y], [x, y], [-x, y]] as const
      for (let i = 0; i < 4; i++) {
        const [ax, ay] = c[i as 0]
        const [bx, by] = c[((i + 1) % 4) as 0]
        shape.push(ax, ay, low, tone, bx, by, low, tone, bx, by, high, tone, ax, ay, low, tone, bx, by, high, tone, ax, ay, high, tone)
      }
    }
    box(0.06, 0.09, -0.6, 0.86, 0)
    box(0.065, 0.095, 0.86, 1.0, 1)
    const array = gl.createVertexArray()
    gl.bindVertexArray(array)
    buffer(gl, new Float32Array(shape), [{ spot: 0, size: 4, type: gl.FLOAT }])
    const data = new Float32Array(8 * 200)
    const b = buffer(gl, data.byteLength, [
      { spot: 1, size: 4, type: gl.FLOAT, stride: 32, every: 1 },
      { spot: 2, size: 4, type: gl.FLOAT, stride: 32, offset: 16, every: 1 },
    ], gl.DYNAMIC_DRAW)
    return { array, data, buffer: b, pine, post: shape.length / 4 - pine }
  }

  /** Follows the road from the camera into the distance, in small steps. */
  private survey(from: number) {
    let [x, y, z] = [0, 0, 0]
    let s = from
    for (const [i, row] of this.path.entries()) {
      // close rows near the camera, wide ones far away
      const target = from - 14 + i * 1.6 + (i / rows) ** 3 * 640
      if (i === 0) {
        s = target
        const back = from - target
        const w = heading(from - back / 2)
        ;[x, y, z] = [-Math.sin(w) * back, -Math.cos(w) * back, -climb(from) * back]
      }
      while (s < target - 1e-6) {
        const d = Math.min(3, target - s)
        const w = heading(s + d / 2)
        x += Math.sin(w) * d
        y += Math.cos(w) * d
        z += climb(s + d / 2) * d
        s += d
      }
      row.s = s
      row.at = [x, y, z]
      row.way = heading(s)
    }
  }

  /** A place on the road: along, across, above. */
  private spot(s: number, across: number, above = 0): { at: Vec3; way: number } {
    const path = this.path
    let low = 0
    let high = rows - 1
    while (high - low > 1) {
      const middle = (low + high) >> 1
      if ((path[middle] as { s: number }).s > s) high = middle
      else low = middle
    }
    const a = path[low] as (typeof path)[0]
    const b = path[high] as (typeof path)[0]
    const t = clamp((s - a.s) / (b.s - a.s), -0.5, 1.5)
    const way = heading(s)
    return {
      at: [a.at[0] + (b.at[0] - a.at[0]) * t + Math.cos(way) * across, a.at[1] + (b.at[1] - a.at[1]) * t - Math.sin(way) * across, a.at[2] + (b.at[2] - a.at[2]) * t + above],
      way,
    }
  }

  /** Draws the moment `drive` is in. `turned` is how far the visitor's camera looks aside, in radians; `shift` moves the
   *  middle of the picture aside, to make room for something beside the road. */
  draw(drive: Drive, dt: number, brake: number, turned = 0, shift = 0) {
    const { gl, programs: p } = this
    this.clock += dt
    const behind = 6.1 - clamp((drive.speed - 40) / 48, -0.3, 1) * 0.9
    const from = drive.s - behind
    this.survey(from)
    this.cameraX = this.cameraX === null ? drive.x * 0.86 : follow(this.cameraX, drive.x * 0.86, 7, dt)
    const fast = clamp((drive.speed - 20) / 65)
    const wobble = drive.shake * 0.09 + fast * 0.006
    const eye = this.spot(from, this.cameraX, 1.98 + Math.sin(this.clock * 31) * wobble).at
    const yaw = heading(from + 13) + Math.sin(this.clock * 23.7) * wobble * 0.12 + turned
    const pitch = -0.108 + climb(from + 8) * 0.8
    const roll = drive.roll * 0.35 + bend(from + 6) * 2.2
    // the view: forward along the heading, tilted, rolled
    const [cy, sy, cp, sp, cr, sr] = [Math.cos(yaw), Math.sin(yaw), Math.cos(pitch), Math.sin(pitch), Math.cos(roll), Math.sin(roll)]
    const f: Vec3 = [sy * cp, cy * cp, sp]
    const r0: Vec3 = [cy, -sy, 0]
    const u0: Vec3 = [-sy * sp, -cy * sp, cp]
    const r: Vec3 = [r0[0] * cr + u0[0] * sr, r0[1] * cr + u0[1] * sr, u0[2] * sr]
    const u: Vec3 = [u0[0] * cr - r0[0] * sr, u0[1] * cr - r0[1] * sr, u0[2] * cr]
    const k = 1 / (0.60 + fast * 0.07)
    const aspect = this.width / this.height
    const [near, far] = [0.3, 1400]
    const project = new Float32Array([k / aspect * 1.0, 0, 0, 0, 0, k, 0, 0, 0, 0, -(far + near) / (far - near), -1, 0, 0, (-2 * far * near) / (far - near), 0])
    project[8] = -shift
    this.camera = { right: r, up: u, ahead: f, reach: [aspect / k, 1 / k], shift }
    const place = new Float32Array([r[0], u[0], -f[0], 0, r[1], u[1], -f[1], 0, r[2], u[2], -f[2], 0, -(r[0] * eye[0] + r[1] * eye[1] + r[2] * eye[2]), -(u[0] * eye[0] + u[1] * eye[1] + u[2] * eye[2]), f[0] * eye[0] + f[1] * eye[1] + f[2] * eye[2], 1])
    const view = multiply(project, place)
    // from the window back to a direction
    const back = new Float32Array([r[0] * aspect / k, r[1] * aspect / k, r[2] * aspect / k, 0, u[0] / k, u[1] / k, u[2] / k, 0, 0, 0, 0, 0, ...[0, 1, 2].map((i) => (f[i as 0] ?? 0) - ((r[i as 0] ?? 0) * shift * aspect) / k), 1])

    this.fillGround()
    const things = this.fillThings(from)

    gl.bindFramebuffer(gl.FRAMEBUFFER, this.sheet.smooth)
    gl.viewport(0, 0, this.width, this.height)
    gl.enable(gl.DEPTH_TEST)
    gl.disable(gl.CULL_FACE)
    gl.disable(gl.BLEND)
    gl.depthFunc(gl.LEQUAL)
    gl.clear(gl.DEPTH_BUFFER_BIT)
    const sunAt = 0.06
    const sun = unit([Math.sin(sunAt), Math.cos(sunAt), 0.16])
    const shared = { view, eye, sun, sunAt, clock: this.clock }

    p.car.use()
    set(gl, p.car, shared)
    gl.bindVertexArray(this.car.array)
    const lamps = this.lamps.data
    let lit = 0
    const cars = [
      { s: drive.s, x: drive.x, yaw: drive.yaw, roll: drive.roll, paint: [0.022, 0.010, 0.026] as Vec3, brake, mine: 1 },
      ...drive.others.map((o) => ({ s: o.s, x: o.x, yaw: 0, roll: 0, paint: ([[0.16, 0.05, 0.05], [0.10, 0.09, 0.13], [0.04, 0.06, 0.13], [0.20, 0.13, 0.07]] as const)[Math.floor(o.tint * 4) as 0], brake: 0, mine: 0 })),
    ]
    for (const car of cars) {
      const { at, way } = this.spot(car.s, car.x)
      if (car.s < from - 6 || car.s > from + 620) continue
      const w = way + car.yaw
      const slope = climb(car.s)
      const [c, s] = [Math.cos(w), Math.sin(w)]
      const lean = car.roll
      const model = new Float32Array([c, -s, lean, 0, s, c, slope, 0, -lean * c, lean * s, 1, 0, at[0], at[1], at[2], 1])
      set(gl, p.car, { model, paint: car.paint, brake: car.brake, mine: car.mine })
      gl.drawArrays(gl.TRIANGLES, 0, this.car.count)
      // tail: 0.8 m behind the car's own middle of the rear wheels
      for (const side of [-0.62, 0, 0.62]) {
        lamps.set([at[0] - s * 0.86 + c * side, at[1] - c * 0.86 - s * side, at[2] + 0.72, car.mine ? 1.05 + car.brake * 0.8 : 0.75], lit * 4)
        lit++
      }
    }

    p.thing.use()
    set(gl, p.thing, shared)
    gl.bindVertexArray(this.things.array)
    gl.bindBuffer(gl.ARRAY_BUFFER, this.things.buffer)
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.things.data.subarray(0, (things.pines + things.posts) * 8))
    gl.drawArraysInstanced(gl.TRIANGLES, 0, this.things.pine, things.pines)
    if (things.posts) {
      gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 32, things.pines * 32)
      gl.vertexAttribPointer(2, 4, gl.FLOAT, false, 32, things.pines * 32 + 16)
      gl.drawArraysInstanced(gl.TRIANGLES, this.things.pine, this.things.post, things.posts)
      gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 32, 0)
      gl.vertexAttribPointer(2, 4, gl.FLOAT, false, 32, 16)
    }

    const me = this.spot(drive.s, drive.x)
    const w = me.way + drive.yaw
    p.ground.use()
    set(gl, p.ground, { ...shared, glow: 0.55 + brake * 0.8, tail: [me.at[0] - Math.sin(w) * 0.8, me.at[1] - Math.cos(w) * 0.8, me.at[2]], front: [me.at[0] + Math.sin(w) * 3.7, me.at[1] + Math.cos(w) * 3.7, me.at[2]] })
    gl.bindVertexArray(this.ground.array)
    gl.bindBuffer(gl.ARRAY_BUFFER, this.ground.buffer)
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.ground.data)
    gl.drawElements(gl.TRIANGLES, this.ground.count, gl.UNSIGNED_SHORT, 0)

    p.backdrop.use()
    set(gl, p.backdrop, { back, sunAt, clock: this.clock, above: 46, right: r, up: u, ahead: f, sunWay: [Math.sin(sunAt) * 0.993, Math.cos(sunAt) * 0.993, 0.118] })
    gl.drawArrays(gl.TRIANGLES, 0, 3)

    gl.enable(gl.BLEND)
    gl.blendFunc(gl.ONE, gl.ONE)
    gl.depthMask(false)
    p.glow.use()
    set(gl, p.glow, { view, size: [1.15 * k / aspect, 1.15 * k] })
    gl.bindVertexArray(this.lamps.array)
    gl.bindBuffer(gl.ARRAY_BUFFER, this.lamps.buffer)
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, lamps.subarray(0, lit * 4))
    gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, lit)
    gl.depthMask(true)
    gl.disable(gl.BLEND)
    gl.bindVertexArray(null)

    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, this.sheet.smooth)
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, this.sheet.frame)
    gl.blitFramebuffer(0, 0, this.width, this.height, 0, 0, this.width, this.height, gl.COLOR_BUFFER_BIT, gl.NEAREST)
    gl.invalidateFramebuffer(gl.READ_FRAMEBUFFER, [gl.COLOR_ATTACHMENT0, gl.DEPTH_ATTACHMENT])
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
    gl.bindTexture(gl.TEXTURE_2D, this.texture)
    gl.generateMipmap(gl.TEXTURE_2D)
  }

  private fillGround() {
    const { data } = this.ground
    // small numbers, for phones; the marks on the road fit into this length without a gap
    const from = Math.floor((this.path[0]?.s ?? 0) / 4800) * 4800
    let i = 0
    for (const { s, at, way } of this.path) {
      const [c, n] = [Math.cos(way), Math.sin(way)]
      for (const [k, [across, up, rough]] of columns.entries()) {
        const bump = rough ? (Math.sin(s * 0.13 + k * 2.1) + Math.sin(s * 0.047 + k * 5.3) * 1.3) * 0.5 * rough : 0
        data[i++] = at[0] + c * across
        data[i++] = at[1] - n * across
        data[i++] = at[2] + up + bump
        data[i++] = across
        data[i++] = s - from
        data[i++] = k === 4 || k === 5 ? 0 : 1
      }
      for (const up of [0.46, 0.8]) {
        data[i++] = at[0] + c * -6.85
        data[i++] = at[1] - n * -6.85
        data[i++] = at[2] + up
        data[i++] = up * 6
        data[i++] = s - from
        data[i++] = 2
      }
    }
  }

  /** Trees on the hillside and posts on the rail; the same place always has the same tree. */
  private fillThings(from: number): { pines: number; posts: number } {
    const { data } = this.things
    let n = 0
    const put = (at: Vec3, turn: number, size: number, tall: number, tone: number) => {
      data.set([at[0], at[1], at[2], 0, turn, size, tall, tone], n * 8)
      n++
    }
    const gap = 6.5
    for (let cell = Math.ceil((from + 3) / gap); cell * gap < from + 520 && n < 140; cell++) {
      const chance = dice(cell * 7919 + 13)
      const s = cell * gap
      if (chance() < 0.24) continue
      const across = 10 + chance() ** 1.7 * 34
      const up = across < 16 ? 0.75 + ((across - 9.4) / 6.6) * 2.4 : 3.2 + ((across - 16) / 17) * 7
      const tall = 4.6 + chance() * 5.4
      put(this.spot(s + chance() * 4, across, up - 0.9).at, chance() * 6, tall * (0.82 + chance() * 0.3), tall, chance())
    }
    for (let cell = Math.ceil((from + 2) / 3.1); cell * 3.1 < from + 130 && n < 170; cell++) {
      const chance = dice(cell * 104729 + 5)
      if (chance() < 0.42) continue
      const across = 8.3 + chance() * 6.5
      const tall = 0.7 + chance() * 1.1
      put(this.spot(cell * 3.1, across, across < 9.4 ? 0.1 : 0.35 + (across - 9.4) * 0.36).at, chance() * 6, tall * (2.1 + chance()), tall, chance() * 0.7)
    }
    const pines = n
    for (let cell = Math.ceil((from + 0.5) / 4.8); cell * 4.8 < from + 170; cell++) {
      const { at, way } = this.spot(cell * 4.8, -6.95)
      put(at, -way, 1, 1, 2)
    }
    return { pines, posts: n - pines }
  }
}
