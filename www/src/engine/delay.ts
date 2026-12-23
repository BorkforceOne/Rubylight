/** Remembers what the hands did, so that the game can be given what they did a moment earlier. Times are in milliseconds. */
export class Delay {
  private readonly rows: { at: number; what: readonly number[] }[] = []
  private readonly keep: number

  constructor(keep: number) {
    this.keep = keep
  }

  add(at: number, what: readonly number[]) {
    this.rows.push({ at, what })
    while (this.rows.length > 2 && (this.rows[1]?.at ?? at) < at - this.keep) this.rows.shift()
  }

  /** What was there at that time, between two moments a mix of both. */
  read(at: number): readonly number[] {
    const { rows } = this
    let i = rows.length - 1
    while (i > 0 && (rows[i]?.at ?? 0) > at) i--
    const [a, b] = [rows[i], rows[i + 1]]
    if (!a) return []
    if (!b || at <= a.at) return a.what
    const t = (at - a.at) / (b.at - a.at)
    return a.what.map((v, k) => v + ((b.what[k] ?? v) - v) * t)
  }
}
