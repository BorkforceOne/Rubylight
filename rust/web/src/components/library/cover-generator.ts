/**
 * Covers for apps without art of their own: six cuts of one stone. A title always gets the same
 * hue and, unless one is chosen, the same cut. The drawing carries no words: AppCover sets the
 * name over it in the console's own type. Pure TypeScript, so it runs the same in Node and in
 * the browser.
 */
import { isPlayniteMenu } from './cover-art';

export const COVER_STYLES = [
  'gradient',
  'monogram',
  'emblem',
  'editorial',
  'glass',
  'geometric',
] as const;

export type CoverStyle = (typeof COVER_STYLES)[number];

export const COVER_STYLE_OPTIONS: readonly { value: '' | CoverStyle; label: string }[] = [
  { value: '', label: 'Automatic (from title)' },
  { value: 'gradient', label: 'Gradient' },
  { value: 'monogram', label: 'Monogram' },
  { value: 'emblem', label: 'Emblem' },
  { value: 'editorial', label: 'Large title' },
  { value: 'glass', label: 'Glass' },
  { value: 'geometric', label: 'Facets' },
];

export interface CoverOptions {
  name: string;
  style?: CoverStyle | 'auto' | '' | null;
  /** One of the palettes by name, in place of the title's own. */
  hue?: string;
}

/** One hue in three depths. White text on `deep` and on `base` keeps 4.5:1. */
export interface CoverPalette {
  name: string;
  light: string;
  base: string;
  deep: string;
}

const PALETTES: readonly CoverPalette[] = [
  { name: 'ruby', light: '#ff6f92', base: '#b3123c', deep: '#2b0512' },
  { name: 'amber', light: '#ffc766', base: '#9a5508', deep: '#241103' },
  { name: 'emerald', light: '#63efb6', base: '#0a714d', deep: '#021c13' },
  { name: 'ocean', light: '#74e0ff', base: '#096c90', deep: '#021a26' },
  { name: 'cobalt', light: '#8fb0ff', base: '#2a4ec4', deep: '#081036' },
  { name: 'violet', light: '#c3a4ff', base: '#6236c4', deep: '#160a38' },
  { name: 'plum', light: '#ff97dd', base: '#98247a', deep: '#280722' },
  { name: 'slate', light: '#bccbe0', base: '#465a77', deep: '#0f1620' },
];

export function isCoverStyle(value: unknown): value is CoverStyle {
  return typeof value === 'string' && (COVER_STYLES as readonly string[]).includes(value);
}

/** Deterministic 32-bit FNV-1a hash over normalized title text. */
export function hashTitle(name: string): number {
  const key = name.trim().toLowerCase();
  let hash = 0x811c9dc5;
  for (let i = 0; i < key.length; i++) {
    hash ^= key.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash >>> 0;
}

/** The chosen cut, else the title's own. */
export function resolveCoverStyle(name: string, override?: string | null): CoverStyle {
  if (isCoverStyle(override)) return override;
  if (placeIcon(name)) return 'emblem';
  return COVER_STYLES[hashTitle(name) % COVER_STYLES.length] ?? 'gradient';
}

export function coverPalette(name: string): CoverPalette {
  const hash = hashTitle(name);
  // Mix higher bits so style (mod 6) and palette (mod 8) remain independent.
  return PALETTES[(((hash >>> 5) ^ hash) >>> 0) % PALETTES.length] ?? (PALETTES[0] as CoverPalette);
}

/** Repeatable numbers from 0 to 1: the same title always draws the same stone. */
function sequence(seed: number): () => number {
  let state = seed || 1;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), state | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function escapeXml(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

type Point = readonly [number, number];

/** One face of the stone: how far it turns to the light (above 0) or from it (below 0). */
function facet(points: readonly Point[], light: number): string {
  const shape = points.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ');
  return `<polygon points="${shape}" fill="${light >= 0 ? '#fff' : '#000'}" fill-opacity="${Math.abs(light).toFixed(3)}"/>`;
}

/** The product's own cut, for any size: a rhombus of eight faces. */
function gem(cx: number, cy: number, r: number, turn = 0): string {
  const at = (x: number, y: number): Point => {
    const a = (turn * Math.PI) / 180;
    return [cx + r * (x * Math.cos(a) - y * Math.sin(a)), cy + r * (x * Math.sin(a) + y * Math.cos(a))];
  };
  const top = at(0, -1), right = at(1, 0), bottom = at(0, 1), left = at(-1, 0), middle = at(0, 0);
  const shape = [top, right, bottom, left].map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ');
  return `<polygon points="${shape}" fill="url(#stone)"/>` + [
    facet([top, middle, left], 0.3),
    facet([top, at(-0.25, 0), at(-0.68, 0)], 0.24),
    facet([top, right, middle], 0.16),
    facet([top, right, at(0.25, 0)], 0.09),
    facet([left, middle, bottom], -0.08),
    facet([middle, right, bottom], -0.3),
    facet([bottom, at(0.25, 0), at(0.62, 0)], -0.2),
  ].join('');
}

/** A field of facets, brightest where the light comes in. */
function field(W: number, H: number, random: () => number): string {
  const step = 100;
  const cols = Math.ceil(W / step) + 1;
  const rows = Math.ceil(H / step) + 1;
  const grid: Point[][] = [];
  for (let row = 0; row <= rows; row++) {
    grid.push(Array.from({ length: cols + 1 }, (_, col): Point => [
      (col - 0.5) * step + (random() - 0.5) * step * 0.7,
      (row - 0.5) * step + (random() - 0.5) * step * 0.7,
    ]));
  }
  let out = '';
  const shade = (points: readonly [Point, Point, Point]) => {
    const x = (points[0][0] + points[1][0] + points[2][0]) / 3 / W;
    const y = (points[0][1] + points[1][1] + points[2][1]) / 3 / H;
    const away = Math.min(1, Math.hypot(x - 0.2, (y - 0.12) * 1.2));
    return facet(points, 0.34 * (1 - away) - 0.16 * away + (random() - 0.5) * 0.2);
  };
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      const a = grid[row]![col]!, b = grid[row]![col + 1]!, c = grid[row + 1]![col]!, d = grid[row + 1]![col + 1]!;
      out += random() < 0.5 ? shade([a, b, c]) + shade([b, d, c]) : shade([a, b, d]) + shade([a, d, c]);
    }
  }
  return out;
}

/** Desktop and launcher menus are places: they get their own picture. */
function placeIcon(name: string): string {
  const key = name.trim().toLowerCase();
  if (key === 'desktop') return '<rect x="-46" y="-36" width="92" height="60" rx="8"/><path d="M0 24v16M-22 40h44"/>';
  if (isPlayniteMenu(key)) {
    return '<rect x="-45" y="-45" width="36" height="36" rx="8"/><rect x="9" y="-45" width="36" height="36" rx="8"/><rect x="-45" y="9" width="36" height="36" rx="8"/><rect x="9" y="9" width="36" height="36" rx="8"/>';
  }
  if (key.includes('big picture')) {
    return '<path d="M-26-24h52a30 30 0 0 1 29 24l5 24a17 17 0 0 1-30 12L18 20h-36l-12 16a17 17 0 0 1-30-12l5-24a30 30 0 0 1 29-24ZM-28-10v20M-38 0h20M20-6h.1M32 6h.1"/>';
  }
  return '';
}

/** The cover as a self-contained SVG, the same for the same options. */
export function generateCoverSvg(options: CoverOptions): string {
  const style = resolveCoverStyle(options.name, options.style);
  const { light, base, deep } = PALETTES.find((palette) => palette.name === options.hue) ?? coverPalette(options.name);
  const hash = hashTitle(options.name);
  const random = sequence(hash);
  const W = 400;
  const H = 600;
  const size = Math.min(W, H);

  // Large words sit at the top, so there the light comes from below.
  const low = style === 'editorial' || style === 'monogram';
  let art = '';
  if (style === 'gradient') {
    // Two long planes across a lit ground.
    const y = H * (0.34 + random() * 0.16);
    const rise = size * (0.3 + random() * 0.25);
    art = facet([[W, y + rise], [0, y - rise * 0.4], [0, H], [W, H]], -0.14)
      + facet([[W, y + rise * 1.7], [0, y + rise * 0.35], [0, H], [W, H]], -0.2)
      + facet([[W, 0], [W * 0.38, 0], [W, y + rise]], 0.1);
  } else if (style === 'monogram') {
    // A quiet split behind the letters.
    const x = W * (0.55 + random() * 0.25);
    art = facet([[x, 0], [W, 0], [W, H], [x - size * 0.5, H]], 0.08) + facet([[0, 0], [x * 0.7, 0], [0, H * 0.7]], -0.12);
  } else if (style === 'emblem') {
    const cy = H * 0.4;
    const icon = placeIcon(options.name);
    art = icon
      ? `<g transform="translate(${W / 2} ${cy}) scale(1.8)" fill="none" stroke="#fff" stroke-width="6" stroke-linecap="round" stroke-linejoin="round">${icon}</g>`
      : gem(W / 2, cy, size * 0.38);
  } else if (style === 'editorial') {
    // The name fills the top, so the stone sits low and runs off the edge.
    art = gem(W * 0.86, H * 0.84, size * 0.62, random() * 24 - 12);
  } else if (style === 'glass') {
    const cx = W * 0.52;
    const cy = H * 0.38;
    const turn = -14 + random() * 10;
    const pane = (dx: number, dy: number, angle: number, opacity: number) =>
      `<rect x="${(cx + dx - size * 0.24).toFixed(1)}" y="${(cy + dy - size * 0.32).toFixed(1)}" width="${(size * 0.48).toFixed(1)}" height="${(size * 0.64).toFixed(1)}" rx="${(size * 0.06).toFixed(1)}" transform="rotate(${angle.toFixed(1)} ${cx} ${cy})" fill="url(#pane)" fill-opacity="${opacity}" stroke="#fff" stroke-opacity="0.3" stroke-width="1.5"/>`;
    art = pane(-size * 0.16, size * 0.04, turn - 12, 0.5) + pane(0, 0, turn + 4, 0.65) + pane(size * 0.17, -size * 0.02, turn + 20, 0.85);
  } else {
    art = field(W, H, random);
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" role="img" aria-label="${escapeXml(options.name.trim() || 'App')}">`
    + `<defs><linearGradient id="ground" ${low ? 'x1="0.9" y1="1" x2="0.3" y2="0"' : 'x1="0.25" y1="0" x2="0.8" y2="1"'}><stop stop-color="${base}"/><stop offset="1" stop-color="${deep}"/></linearGradient>`
    + `<radialGradient id="light" ${low ? 'cx="1" cy="0.95" r="0.75"' : 'cx="0.15" cy="0.02" r="0.9"'}><stop stop-color="${light}" stop-opacity="0.7"/><stop offset="1" stop-color="${light}" stop-opacity="0"/></radialGradient>`
    + `<linearGradient id="stone" x1="0" y1="0" x2="1" y2="1"><stop stop-color="${light}"/><stop offset="1" stop-color="${base}"/></linearGradient>`
    + `<linearGradient id="pane" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#fff" stop-opacity="0.55"/><stop offset="1" stop-color="#fff" stop-opacity="0.06"/></linearGradient>`
    + `<linearGradient id="floor" x1="0" y1="0.45" x2="0" y2="1"><stop stop-color="${deep}" stop-opacity="0"/><stop offset="1" stop-color="${deep}" stop-opacity="0.92"/></linearGradient></defs>`
    + `<rect width="${W}" height="${H}" fill="url(#ground)"/><rect width="${W}" height="${H}" fill="url(#light)"/>${art}`
    + (style === 'editorial' ? '' : `<rect width="${W}" height="${H}" fill="url(#floor)"/>`) + '</svg>';
}

/** The cover as a data URL for `<img src>`. */
export function generateCoverDataUrl(options: CoverOptions): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(generateCoverSvg(options))}`;
}

/** Rubylight's own stone: the picture on sign-in, on an invite and where a TV pairs. */
export const brandStone = (): string => generateCoverDataUrl({ name: 'Rubylight', style: 'geometric', hue: 'ruby' });
