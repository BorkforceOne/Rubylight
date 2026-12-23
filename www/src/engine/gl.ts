/** The little of WebGL2 this page needs: programs, buffers, pictures. */

export type GL = WebGL2RenderingContext

export interface Program {
  use(): void
  at: Record<string, WebGLUniformLocation>
  /** False while the driver still compiles in the background. */
  ready(): boolean
}

const head = '#version 300 es\nprecision highp float;\nprecision highp int;\n'

/** One triangle that covers the whole picture. */
export const whole = `
void main(){ vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2)*2.-1.; gl_Position=vec4(p,0.,1.); }`

export function program(gl: GL, vertex: string, fragment: string): Program {
  const handle = gl.createProgram()
  const shaders = [
    [gl.VERTEX_SHADER, vertex],
    [gl.FRAGMENT_SHADER, fragment],
  ].map(([kind, source]) => {
    const shader = gl.createShader(kind as number) as WebGLShader
    gl.shaderSource(shader, head + (source as string))
    gl.compileShader(shader)
    gl.attachShader(handle, shader)
    return shader
  })
  gl.linkProgram(handle)
  const parallel = gl.getExtension('KHR_parallel_shader_compile')
  const at: Record<string, WebGLUniformLocation> = {}
  let known = false
  const finish = () => {
    if (known) return
    known = true
    if (!gl.getProgramParameter(handle, gl.LINK_STATUS) && !gl.isContextLost()) {
      const why = shaders.map((s) => gl.getShaderInfoLog(s) ?? '').join('\n') + (gl.getProgramInfoLog(handle) ?? '')
      throw new Error(`shader: ${why.trim()}`)
    }
    for (let i = 0; i < (gl.getProgramParameter(handle, gl.ACTIVE_UNIFORMS) as number); i++) {
      const info = gl.getActiveUniform(handle, i)
      const spot = info && gl.getUniformLocation(handle, info.name)
      if (info && spot) at[info.name.replace('[0]', '')] = spot
    }
  }
  return {
    at,
    use() {
      finish()
      gl.useProgram(handle)
    },
    ready: () => known || !parallel || (gl.getProgramParameter(handle, parallel.COMPLETION_STATUS_KHR) as boolean),
  }
}

/** Uniforms by name; a name the compiler dropped is skipped. */
export function set(gl: GL, p: Program, values: Record<string, number | readonly number[] | Float32Array>) {
  for (const name in values) {
    const at = p.at[name]
    const v = values[name]
    if (!at || v === undefined) continue
    if (typeof v === 'number') gl.uniform1f(at, v)
    else if (v.length === 2) gl.uniform2fv(at, v)
    else if (v.length === 3) gl.uniform3fv(at, v)
    else if (v.length === 4) gl.uniform4fv(at, v)
    else if (v.length === 16) gl.uniformMatrix4fv(at, false, v as Float32Array)
    else gl.uniform3fv(at, v) // a row of colours
  }
}

export function sampler(gl: GL, p: Program, name: string, slot: number) {
  const at = p.at[name]
  if (at) gl.uniform1i(at, slot)
}

interface Attribute {
  spot: number
  size: number
  type: number
  scaled?: boolean
  stride?: number
  offset?: number
  every?: number
}

export function buffer(gl: GL, data: AllowSharedBufferSource | number, attributes: Attribute[], usage: number = gl.STATIC_DRAW): WebGLBuffer {
  const b = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, b)
  if (typeof data === 'number') gl.bufferData(gl.ARRAY_BUFFER, data, usage)
  else gl.bufferData(gl.ARRAY_BUFFER, data, usage)
  for (const a of attributes) {
    gl.enableVertexAttribArray(a.spot)
    gl.vertexAttribPointer(a.spot, a.size, a.type, a.scaled ?? false, a.stride ?? 0, a.offset ?? 0)
    if (a.every) gl.vertexAttribDivisor(a.spot, a.every)
  }
  return b
}

export function indices(gl: GL, data: AllowSharedBufferSource): WebGLBuffer {
  const b = gl.createBuffer()
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, b)
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, data, gl.STATIC_DRAW)
  return b
}

interface TextureOptions {
  mips?: boolean
  /** The smallest step the picture is drawn at; keeps small islands of a light map from running into each other. */
  most?: number
  repeat?: boolean
}

export function picture(gl: GL, source: TexImageSource, options: TextureOptions): WebGLTexture {
  const texture = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, source)
  filter(gl, options)
  return texture
}

export function filter(gl: GL, options: TextureOptions) {
  const wrap = options.repeat ? gl.REPEAT : gl.CLAMP_TO_EDGE
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, wrap)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, wrap)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, options.mips ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR)
  if (options.mips) {
    if (options.most !== undefined) gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAX_LEVEL, options.most)
    gl.generateMipmap(gl.TEXTURE_2D)
  }
}

/** A picture file, decoded away from the main thread and left exactly as stored. */
export async function load(url: string): Promise<ImageBitmap> {
  const answer = await fetch(url)
  if (!answer.ok) throw new Error(`${url}: ${answer.status}`)
  return createImageBitmap(await answer.blob(), { colorSpaceConversion: 'none', premultiplyAlpha: 'none' })
}
