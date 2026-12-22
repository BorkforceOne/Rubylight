// The controller drawn over the picture, for a phone or tablet without one: which finger holds
// what, and the pad that makes. It is a standard pad to everything behind it, so the PC sees one
// controller more. Pure: callers pass the time, so BrowserPlay.test.mjs tests it in Node.
import type { PadSnapshot } from './gamepad';

/** Whether the pages show it: this browser's choice. */
export const SCREEN_PAD_KEY = 'rubylight.play.screenpad';

export function savedScreenPad(storage?: Pick<Storage, 'getItem'>): boolean {
  try {
    return (storage ?? localStorage).getItem(SCREEN_PAD_KEY) === '1';
  } catch {
    return false;
  }
}

export function saveScreenPad(on: boolean, storage?: Pick<Storage, 'setItem'>) {
  try {
    (storage ?? localStorage).setItem(SCREEN_PAD_KEY, on ? '1' : '0');
  } catch {
    // Not remembered; it is off again next time.
  }
}

/** The id it plays under, past any index a browser gives a real pad. */
export const SCREEN_PAD_ID = 100;
/** Its state goes again this often, sooner than the 250 ms after which every pad's does. */
export const SCREEN_PAD_ALIVE_MS = 200;

/** A button of the standard mapping, the D-pad, or a stick. */
export type Part = { button: number } | { dpad: true } | { stick: 'left' | 'right' };
type Box = { left: number; top: number; width: number; height: number };
type Held = { part: Part; box: Box; x: number; y: number; click: boolean };

const DPAD = { up: 12, down: 13, left: 14, right: 15 } as const;
const STICK_CLICK = { left: 10, right: 11 } as const;
const BUTTONS = 17;
/** The middle of the D-pad presses nothing; beyond it a diagonal presses two directions. */
const DPAD_DEAD = 0.12;
const DIAGONAL = Math.tan(Math.PI / 8);
/** A stick touched twice this quickly is clicked for as long as the finger stays. */
const DOUBLE_TAP_MS = 280;

export class ScreenPad {
  private held = new Map<number, Held>();
  private lastStick: { stick: string; at: number } | null = null;

  /** A finger touches `part`, which covers `box` on the screen. */
  down(id: number, part: Part, box: Box, x: number, y: number, now: number) {
    let click = false;
    if ('stick' in part) {
      click = this.lastStick?.stick === part.stick && now - this.lastStick.at <= DOUBLE_TAP_MS;
      this.lastStick = click ? null : { stick: part.stick, at: now };
    }
    this.held.set(id, { part, box, x, y, click });
  }

  /** False when the finger holds nothing here. */
  move(id: number, x: number, y: number): boolean {
    const held = this.held.get(id);
    if (!held) return false;
    held.x = x;
    held.y = y;
    return true;
  }

  up(id: number): boolean {
    return this.held.delete(id);
  }

  reset() {
    this.held.clear();
    this.lastStick = null;
  }

  /** Where the finger on a stick or the D-pad is, from the middle: -1 to 1 each way, inside the circle for a stick. */
  private static from({ part, box, x, y }: Held): [number, number] {
    const dx = (x - box.left - box.width / 2) / (box.width / 2);
    const dy = (y - box.top - box.height / 2) / (box.height / 2);
    const far = 'stick' in part ? Math.max(1, Math.hypot(dx, dy)) : 1;
    return [dx / far, dy / far];
  }

  snapshot(): PadSnapshot {
    const pressed = new Set<number>();
    const axes = [0, 0, 0, 0];
    for (const held of this.held.values()) {
      const { part, click } = held;
      if ('button' in part) {
        pressed.add(part.button);
        continue;
      }
      const [x, y] = ScreenPad.from(held);
      if ('stick' in part) {
        const first = part.stick === 'left' ? 0 : 2;
        axes[first] = x;
        axes[first + 1] = y;
        if (click) pressed.add(STICK_CLICK[part.stick]);
      } else if (Math.hypot(x, y) > DPAD_DEAD) {
        if (Math.abs(x) > Math.abs(y) * DIAGONAL) pressed.add(x < 0 ? DPAD.left : DPAD.right);
        if (Math.abs(y) > Math.abs(x) * DIAGONAL) pressed.add(y < 0 ? DPAD.up : DPAD.down);
      }
    }
    return {
      index: SCREEN_PAD_ID,
      id: 'On-screen controls',
      mapping: 'standard',
      buttons: Array.from({ length: BUTTONS }, (_, index) => ({ pressed: pressed.has(index), value: pressed.has(index) ? 1 : 0 })),
      axes,
    };
  }
}
