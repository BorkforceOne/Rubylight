import { macHost } from '../../lib/platform';

// The host reads a flat list of decimal or hex Windows virtual keys. A later
// entry for the same key wins, including over the built-in modifier mappings.
export type KeyPair = readonly [number, number];

const keys = new Map<number, string>([
  [8, 'Backspace'], [9, 'Tab'], [13, 'Enter'], [16, 'Shift'], [17, 'Ctrl'], [18, 'Alt'],
  [19, 'Pause'], [20, 'Caps Lock'], [27, 'Esc'], [32, 'Space'], [33, 'Page Up'], [34, 'Page Down'],
  [35, 'End'], [36, 'Home'], [37, '←'], [38, '↑'], [39, '→'], [40, '↓'],
  [44, 'Print Screen'], [45, 'Insert'], [46, 'Delete'], [91, macHost ? 'Left ⌘' : 'Left Windows'], [92, macHost ? 'Right ⌘' : 'Right Windows'],
  [93, 'Menu'], [106, 'Num ×'], [107, 'Num +'], [109, 'Num −'], [110, 'Num .'], [111, 'Num /'],
  [144, 'Num Lock'], [145, 'Scroll Lock'], [160, 'Left Shift'], [161, 'Right Shift'],
  [162, 'Left Ctrl'], [163, 'Right Ctrl'], [164, 'Left Alt'], [165, 'Right Alt'],
  [173, 'Mute'], [174, 'Volume down'], [175, 'Volume up'], [176, 'Next track'],
  [177, 'Previous track'], [178, 'Stop'], [179, 'Play / pause'],
  [186, ';'], [187, '='], [188, ','], [189, '-'], [190, '.'], [191, '/'], [192, '\x60'],
  [219, '['], [220, '\\'], [221, ']'], [222, "'"],
]);
for (let key = 65; key <= 90; key++) keys.set(key, String.fromCharCode(key));
for (let n = 0; n < 10; n++) {
  keys.set(48 + n, String(n));
  keys.set(96 + n, `Num ${n}`);
}
for (let n = 1; n <= 24; n++) keys.set(111 + n, `F${n}`);

export const keyNames: ReadonlyMap<number, string> = keys;
export const keyName = (key: number) => keys.get(key) ?? '0x' + key.toString(16).toUpperCase();

function keyCode(value: unknown): number | undefined {
  if (typeof value === 'string' && /^(?:0x[\da-f]+|\+?\d+)$/i.test(value.trim())) value = Number(value);
  return typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= 65535 ? value : undefined;
}

/** Never silently replace an unreadable imported mapping with an empty list. */
export function readKeyPairs(value: unknown): KeyPair[] | null {
  if (value == null || value === '') return [];
  if (typeof value === 'string') {
    // Older configuration files also use unquoted hex literals.
    const list = value.trim();
    if (!list.startsWith('[') || !list.endsWith(']')) return null;
    const body = list.slice(1, -1).trim();
    value = body ? body.split(',').map(part => part.trim().replace(/^"(.*)"$/, '$1')) : [];
  }
  if (!Array.isArray(value) || value.length % 2 !== 0) return null;
  const pairs = new Map<number, number>();
  for (let i = 0; i < value.length; i += 2) {
    const from = keyCode(value[i]);
    const to = keyCode(value[i + 1]);
    if (from === undefined || to === undefined) return null;
    pairs.set(from, to);
  }
  return [...pairs];
}
