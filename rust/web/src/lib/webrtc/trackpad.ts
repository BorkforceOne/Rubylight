// The picture as a laptop's touchpad: a finger moves the pointer, a tap clicks. The gestures, their
// limits and the acceleration are those of Nightjar's Touchpad mode
// (client/protocol/policy/src/touch_modes.rs), so a phone's browser feels like the app. Pure:
// callers pass the time, so BrowserPlay.test.mjs tests it in Node.

/** Whether a finger is a touchpad on the play and guest pages: this browser's choice. */
export const TRACKPAD_KEY = 'rubylight.play.trackpad';

export function savedTrackpad(storage?: Pick<Storage, 'getItem'>): boolean {
  try {
    return (storage ?? localStorage).getItem(TRACKPAD_KEY) === '1';
  } catch {
    return false;
  }
}

export function saveTrackpad(on: boolean, storage?: Pick<Storage, 'setItem'>) {
  try {
    (storage ?? localStorage).setItem(TRACKPAD_KEY, on ? '1' : '0');
  } catch {
    // Not remembered; a finger is the mouse again next time.
  }
}

const TAP_MAX_MS = 260;
const TAP_SLOP_PX = 18;
const DOUBLE_TAP_MS = 280;
const DOUBLE_TAP_SLOP_PX = 36;
/** Pixels of scrolling for each pixel a finger moves; two fingers count twice. */
const SCROLL = 4;

/** Slow motion stays exact, a flick crosses the screen. */
export function acceleration(distance: number, ms: number): number {
  const speed = distance / Math.max(1, ms);
  if (speed < 0.25) return 1;
  if (speed < 1.5) return 1 + (speed - 0.25) * 0.9;
  return Math.min(2.4, 2.125 + (speed - 1.5) * 0.25);
}

export interface TrackpadActions {
  /** The pointer moves by whole pixels. */
  move(dx: number, dy: number): void;
  /** Scrolling with the signs of a wheel event. */
  scroll(dx: number, dy: number): void;
  /** A DOM button: 0 left, 2 right. */
  button(button: number, down: boolean): void;
}

type Finger = { x: number; y: number; startX: number; startY: number };

export class Trackpad {
  private fingers = new Map<number, Finger>();
  /** The most fingers down at once since the first one: lifting one of two moves nothing. */
  private most = 0;
  private startedAt = 0;
  private movedAt = 0;
  private moved = false;
  private dragging = false;
  private lastTap: { at: number; x: number; y: number } | null = null;
  /** What a whole pixel leaves over. */
  private restX = 0;
  private restY = 0;

  constructor(private act: TrackpadActions) {}

  /** `first`: no other finger touches the screen, so one still known here was lifted unseen. */
  down(id: number, x: number, y: number, now: number, first = false) {
    if (first && this.fingers.size) this.cancel();
    if (!this.fingers.size) {
      this.most = 0;
      this.startedAt = now;
      this.moved = false;
      this.restX = this.restY = 0;
    }
    this.fingers.set(id, { x, y, startX: x, startY: y });
    this.most = Math.max(this.most, this.fingers.size);
    this.movedAt = now;
    // A tap and a finger down again is a drag, or a double click when it does not move.
    const tap = this.lastTap;
    this.lastTap = null;
    if (this.most === 1 && tap && now - tap.at <= DOUBLE_TAP_MS && Math.hypot(x - tap.x, y - tap.y) <= DOUBLE_TAP_SLOP_PX) {
      this.dragging = true;
      this.act.button(0, true);
    }
  }

  move(id: number, x: number, y: number, now: number) {
    const finger = this.fingers.get(id);
    if (!finger) return;
    const dx = x - finger.x;
    const dy = y - finger.y;
    finger.x = x;
    finger.y = y;
    if (Math.hypot(x - finger.startX, y - finger.startY) > TAP_SLOP_PX) this.moved = true;
    const ms = now - this.movedAt;
    this.movedAt = now;
    if (this.most === 1) {
      const gain = acceleration(Math.hypot(dx, dy), ms);
      this.restX += dx * gain;
      this.restY += dy * gain;
      const wholeX = Math.trunc(this.restX);
      const wholeY = Math.trunc(this.restY);
      this.restX -= wholeX;
      this.restY -= wholeY;
      if (wholeX || wholeY) this.act.move(wholeX, wholeY);
    } else if (this.most === 2 && this.fingers.size === 2 && this.moved && !this.dragging) {
      // The page follows the fingers, as on a phone.
      this.act.scroll(-dx * SCROLL, -dy * SCROLL);
    }
  }

  up(id: number, now: number) {
    const finger = this.fingers.get(id);
    if (!finger) return;
    this.fingers.delete(id);
    if (this.fingers.size) return;
    const tapped = !this.moved && now - this.startedAt <= TAP_MAX_MS;
    if (this.dragging) {
      this.dragging = false;
      this.act.button(0, false);
    } else if (tapped && this.most <= 2) {
      const button = this.most === 1 ? 0 : 2;
      this.act.button(button, true);
      this.act.button(button, false);
      if (button === 0) this.lastTap = { at: now, x: finger.x, y: finger.y };
    }
  }

  /** The browser took the fingers away, or the page lost the focus: nothing is held or clicked. */
  cancel() {
    this.fingers.clear();
    this.lastTap = null;
    if (!this.dragging) return;
    this.dragging = false;
    this.act.button(0, false);
  }
}
