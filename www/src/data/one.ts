/** The way of one picture, in milliseconds. The numbers are published in rust/performance/2026-10.md, "October 23: Rust
 *  engine against the C engine on Android (B8)": the Rust column of the HEVC table (medians of four runs) and the 1 % row
 *  of "Loss recovery". New numbers go in here: the film, the page's lengths and the answers follow them. What they were
 *  measured with is in `method` in components/home/text.ts and has to be written anew. */

/** host_total: from the game's finished picture on the PC until its last packet is out. */
export const fold = 3.6
/** network_last: from the last packet out until the picture is complete on the handheld. */
export const fly = 1.5
/** client_total: from the first packet in until the handheld has unpacked the picture. */
export const open = 1.5
/** end_to_end: measured as a whole. Medians don't add up exactly, so this isn't the sum. */
export const ready = 6.9
/** At 60 frames per second the next one follows after this time. */
export const next = 16.7

/** Packets rebuilt in 75 seconds with 1 in 100 lost on purpose, and how long the run was. */
export const rebuilt = 1950

/** A time as the two languages write it. */
export const said = (value: number) => ({ en: `${value} ms`, de: `${String(value).replace('.', ',')} ms` })
