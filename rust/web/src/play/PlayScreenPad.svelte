<script lang="ts">
  /**
   * The controller over the picture, which the play and guest pages share. Each touch goes out at
   * once, not with the next frame. Between the controls the picture stays free for a finger. Solid
   * shapes, no blur: they lie on live video.
   */
  import { onDestroy, onMount, untrack } from 'svelte';
  import type { PadSnapshot } from '../lib/webrtc/gamepad';
  import { ScreenPad, SCREEN_PAD_ALIVE_MS, type Part } from '../lib/webrtc/screen-pad';

  let {
    send,
    paused = false,
  }: {
    /** The pad as it is now; null once it is taken away. */
    send: (pad: PadSnapshot | null) => void;
    /** A menu is open: hidden, and nothing held, but still plugged in for the game. */
    paused?: boolean;
  } = $props();

  const pad = new ScreenPad();
  let shown = $state.raw(pad.snapshot());
  let timer: ReturnType<typeof setTimeout> | undefined;

  function changed() {
    const now = pad.snapshot();
    shown = now;
    send(now);
    clearTimeout(timer);
    timer = setTimeout(changed, SCREEN_PAD_ALIVE_MS);
  }

  function letGo() {
    pad.reset();
    changed();
  }

  $effect(() => {
    if (paused) untrack(letGo);
  });

  function touch(event: PointerEvent, part: Part) {
    // Keeps the focus, and with it the keyboard and mouse, on the picture, and the guest page's bar away.
    event.preventDefault();
    event.stopPropagation();
    const box = event.currentTarget as HTMLElement;
    box.setPointerCapture(event.pointerId);
    pad.down(event.pointerId, part, box.getBoundingClientRect(), event.clientX, event.clientY, event.timeStamp);
    changed();
  }
  function move(event: PointerEvent) {
    if (!pad.move(event.pointerId, event.clientX, event.clientY)) return;
    event.stopPropagation();
    changed();
  }
  const lift = (event: PointerEvent) => pad.up(event.pointerId) && changed();

  onMount(changed);
  onDestroy(() => {
    clearTimeout(timer);
    send(null);
  });

  const SHOULDERS = [
    { side: 'left', buttons: [{ button: 6, name: 'LT' }, { button: 4, name: 'LB' }] },
    { side: 'right', buttons: [{ button: 5, name: 'RB' }, { button: 7, name: 'RT' }] },
  ] as const;
  const FACE = [
    { button: 3, name: 'Y' },
    { button: 2, name: 'X' },
    { button: 1, name: 'B' },
    { button: 0, name: 'A' },
  ] as const;
  const MIDDLE = [
    { button: 8, name: 'View' },
    { button: 16, name: 'Guide' },
    { button: 9, name: 'Menu' },
  ] as const;
  const STICKS = [
    { stick: 'left', axis: 0 },
    { stick: 'right', axis: 2 },
  ] as const;
  const knob = (value: number | undefined) => `${(value ?? 0) * 30}%`;
</script>

<svelte:window onblur={letGo} />

{#snippet key(button: number, name: string)}
  <span role="presentation" class="key" class:on={shown.buttons[button]?.pressed} onpointerdown={(event) => touch(event, { button })} onpointermove={move} onpointerup={lift} onpointercancel={lift}>{name}</span>
{/snippet}

<!-- Fingers only: a screen reader’s user has the PC’s own controls, keys and a real pad. -->
<div class="pad" aria-hidden="true" hidden={paused} oncontextmenu={(event) => event.preventDefault()}>
  {#each SHOULDERS as { side, buttons } (side)}
    <div class="shoulders {side}">{#each buttons as { button, name } (button)}{@render key(button, name)}{/each}</div>
  {/each}
  {#each STICKS as { stick, axis } (stick)}
    <div role="presentation" class="round {stick}-stick" class:on={shown.buttons[stick === 'left' ? 10 : 11]?.pressed} onpointerdown={(event) => touch(event, { stick })} onpointermove={move} onpointerup={lift} onpointercancel={lift}>
      <span class="knob" style:left={knob(shown.axes[axis])} style:top={knob(shown.axes[axis + 1])}></span>
    </div>
  {/each}
  <div role="presentation" class="round dpad" onpointerdown={(event) => touch(event, { dpad: true })} onpointermove={move} onpointerup={lift} onpointercancel={lift}>
    {#each [12, 13, 14, 15] as button (button)}<span class="way way-{button}" class:on={shown.buttons[button]?.pressed}></span>{/each}
  </div>
  <div class="face">{#each FACE as { button, name } (button)}{@render key(button, name)}{/each}</div>
  <div class="middle">{#each MIDDLE as { button, name } (button)}{@render key(button, name)}{/each}</div>
</div>

<style>
  .pad {
    /* One key: a thumb's width, and four rows of them fit a phone held sideways. */
    --u: clamp(40px, 12vmin, 64px);
    --edge: max(var(--space-3), env(safe-area-inset-left), env(safe-area-inset-right));
    --foot: max(var(--space-3), env(safe-area-inset-bottom));
    position: absolute;
    inset: 0;
    z-index: var(--z-raised);
    opacity: 0.6;
    font-size: calc(var(--u) * 0.34);
    font-weight: var(--weight-bold);
    pointer-events: none;
    user-select: none;
    -webkit-user-select: none;
    -webkit-touch-callout: none;
  }
  .pad[hidden] {
    display: none;
  }
  .pad > div {
    position: absolute;
  }
  .key,
  .round {
    border: 2px solid var(--media-line-strong);
    background: var(--media-panel);
    color: var(--media-ink);
    pointer-events: auto;
    touch-action: none;
  }
  .key {
    display: grid;
    place-items: center;
    box-sizing: border-box;
    min-width: var(--u);
    height: var(--u);
    border-radius: var(--radius-pill);
  }
  .key.on,
  .round.on,
  .way.on {
    background: var(--media-accent);
    color: var(--media-accent-ink);
  }
  /* Within reach of the thumbs, and clear of the stats and the menu's handle at the top edge. */
  .shoulders {
    bottom: calc(var(--foot) + var(--u) * 6.1);
    display: flex;
    gap: var(--space-2);
  }
  .shoulders.left {
    left: var(--edge);
  }
  .shoulders.right {
    right: var(--edge);
  }
  .round {
    box-sizing: border-box;
    width: calc(var(--u) * 2.8);
    height: calc(var(--u) * 2.8);
    border-radius: 50%;
  }
  .knob {
    position: relative;
    display: block;
    width: 40%;
    height: 40%;
    margin: 30%;
    border-radius: 50%;
    background: var(--media-ink-2);
  }
  .left-stick {
    bottom: calc(var(--foot) + var(--u) * 3);
    left: var(--edge);
  }
  .dpad {
    bottom: var(--foot);
    left: var(--edge);
  }
  .right-stick {
    right: var(--edge);
    bottom: var(--foot);
  }
  .face {
    right: var(--edge);
    bottom: calc(var(--foot) + var(--u) * 3);
    width: calc(var(--u) * 2.8);
    height: calc(var(--u) * 2.8);
  }
  .face .key {
    position: absolute;
  }
  .face .key:nth-child(1) {
    top: 0;
    left: calc(50% - var(--u) / 2);
  }
  .face .key:nth-child(2) {
    top: calc(50% - var(--u) / 2);
    left: 0;
  }
  .face .key:nth-child(3) {
    top: calc(50% - var(--u) / 2);
    right: 0;
  }
  .face .key:nth-child(4) {
    bottom: 0;
    left: calc(50% - var(--u) / 2);
  }
  .middle {
    bottom: var(--foot);
    left: 50%;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    transform: translateX(-50%);
  }
  .middle .key {
    padding-inline: var(--space-2);
    font-size: calc(var(--u) * 0.26);
  }
  .way {
    position: absolute;
    width: 24%;
    height: 24%;
    border-radius: var(--radius-sm);
    background: var(--media-ink-2);
  }
  .way-12 {
    top: 8%;
    left: 38%;
  }
  .way-13 {
    bottom: 8%;
    left: 38%;
  }
  .way-14 {
    top: 38%;
    left: 8%;
  }
  .way-15 {
    top: 38%;
    right: 8%;
  }
  /* Sideways there is room beside the thumbs' first places, and little above them. */
  @media (orientation: landscape) {
    .dpad {
      left: calc(var(--edge) + var(--u) * 2.4);
    }
    .right-stick {
      right: calc(var(--edge) + var(--u) * 2.4);
    }
    .left-stick,
    .face {
      bottom: calc(var(--foot) + var(--u) * 2.4);
    }
    .shoulders {
      bottom: calc(var(--foot) + var(--u) * 5.4);
    }
    .middle {
      flex-direction: row;
    }
  }
</style>
