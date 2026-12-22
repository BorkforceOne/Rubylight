/**
 * On-demand gamepad polling helpers shared by `/play/` and `/guest/`.
 * Prevents unconditional 60-240 Hz `requestAnimationFrame` loops when no gamepad is
 * connected (and no hold-to-open key is active).
 */

export type GamepadSource = {
  getGamepads?: () => ArrayLike<unknown> | null | undefined;
};

/** Counts currently connected (non-null) gamepads from a Navigator-like source. */
export function countConnectedPads(nav: GamepadSource | null | undefined = safeNavigator()): number {
  if (!nav?.getGamepads) return 0;
  try {
    const pads = nav.getGamepads();
    if (!pads) return 0;
    let count = 0;
    for (let i = 0; i < pads.length; i++) {
      if (pads[i]) count++;
    }
    return count;
  } catch {
    return 0;
  }
}

/** True while an active gamepad or secondary hold condition requires rAF ticks. */
export function shouldPollGamepadLoop(connectedPads: number, holdActive = false): boolean {
  return connectedPads > 0 || holdActive;
}

/** How often the pads are read while a game plays. Chromium asks the pads themselves as often. */
export const PAD_READ_MS = 4;

/**
 * Reads the pads between two animation frames while a game has them: with frames alone a press
 * waits 8 ms on average at 60 Hz, and 17 at worst. The page's frame loop goes on as before and
 * says in each frame, with `run`, whether a game plays; menus, and browsers that are not `able`
 * to do more, stay with frames.
 */
export class PadReads {
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private read: (now: number) => void,
    private able: boolean,
  ) {}

  run(playing: boolean) {
    if (!playing) {
      clearTimeout(this.timer);
      this.timer = undefined;
    } else if (this.able) this.timer ??= setTimeout(this.tick, PAD_READ_MS);
  }

  private readonly tick = () => {
    this.timer = setTimeout(this.tick, PAD_READ_MS);
    try {
      this.read(performance.now());
    } catch (error) {
      // The next frame starts the reads again, so a lasting fault is told once a frame.
      this.run(false);
      console.error('Gamepad read failed:', error);
    }
  };
}

function safeNavigator(): GamepadSource | undefined {
  return typeof navigator !== 'undefined' ? navigator : undefined;
}
