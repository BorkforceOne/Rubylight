/** Folded paper for drawings on /nightjar/: takes corners with a height and faces between them, and says how much light
 *  each face gets from a lamp at the upper left. Runs while the site is built; the browser gets plain paths. */

/** x and y as in the drawing, z towards the viewer. */
export type Corner = readonly [x: number, y: number, z: number]

export interface Face {
  d: string
  /** 0 (in the shade) to 9 (in the light): the class l0 to l9, coloured in Facets.astro. */
  light: number
}

const lamp = [-0.42, -0.62, 0.66] as const
const n = (value: number) => Number(value.toFixed(1))

/** One face through these corners. */
export function face(corners: readonly Corner[]): Face {
  // Newell's way to a face's direction: works for any number of corners, even when they aren't quite in one plane.
  let x = 0
  let y = 0
  let z = 0
  for (const [i, a] of corners.entries()) {
    const b = corners[(i + 1) % corners.length] ?? a
    x += (a[1] - b[1]) * (a[2] + b[2])
    y += (a[2] - b[2]) * (a[0] + b[0])
    z += (a[0] - b[0]) * (a[1] + b[1])
  }
  const length = Math.hypot(x, y, z) * Math.sign(z || 1)
  const shine = (x * lamp[0] + y * lamp[1] + z * lamp[2]) / length
  return {
    d: `M${corners.map((corner) => `${n(corner[0])} ${n(corner[1])}`).join('L')}Z`,
    light: Math.min(9, Math.max(0, Math.round(shine * 9.4))),
  }
}

/** The same corners on the other side of a line down the middle. */
export const mirrored = (corners: readonly Corner[], middle: number): Corner[] => corners.map(([x, y, z]) => [2 * middle - x, y, z])

/** A disc cut from paper with a bevelled rim: `parts` faces around a flat middle. */
export function disc(radius: number, flat: number, height: number, parts = 12, turn = 0): Face[] {
  const at = (i: number, r: number, z: number): Corner => {
    const angle = ((i + turn) / parts) * 2 * Math.PI
    return [Math.cos(angle) * r, Math.sin(angle) * r, z]
  }
  const rim = Array.from({ length: parts }, (_, i) => face([at(i, radius, 0), at(i + 1, radius, 0), at(i + 1, flat, height), at(i, flat, height)]))
  return [...rim, face(Array.from({ length: parts }, (_, i) => at(i, flat, height)))]
}
