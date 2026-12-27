<script lang="ts">
  import FailureText from '../components/FailureText.svelte';
  /**
   * The play page's pairing screen: the PIN this browser made, large enough to read from the couch,
   * and where to enter it. The page waits for the PC to confirm it; a wrong or expired one offers a
   * new PIN.
   */
  import { brandStone } from '../components/library/cover-generator';

  let { pin, name, error, detail, onretry }: { pin: string; /** This browser, as the PC's Devices page will name it. */ name: string; error: string; detail?: string; onretry: () => void } = $props();
  const stone = brandStone();
</script>

<section class="pair" aria-labelledby="pair-title">
  <div class="words">
    <h1 id="pair-title">Pair with your PC</h1>
    <p class="where">On your PC, open Rubylight, go to <strong>Devices</strong> and enter this PIN.</p>
    <p class="pin num" class:spent={!!error} aria-label="PIN {pin.split('').join(' ')}">
      {#each pin.split('') as digit, index (index)}<span aria-hidden="true">{digit}</span>{/each}
    </p>
    {#if error}
      <div class="error" role="alert"><FailureText title={error} {detail} /></div>
      <div><button class="action" data-nav onclick={onretry}>New PIN</button></div>
    {:else}
      <p class="waiting" role="status"><span class="pulse" aria-hidden="true"></span>Waiting for the PC…</p>
    {/if}
    <p class="device">Your PC lists this device as <strong>{name}</strong>.</p>
  </div>
  <img class="stone" src={stone} alt="" draggable="false" />
</section>

<style>
  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 0.8fr);
    align-items: center;
    gap: 3em;
  }
  .words {
    display: grid;
    gap: 0.9em;
    min-width: 0;
  }
  h1,
  p {
    margin: 0;
  }
  h1 {
    font-size: 2.6em;
    letter-spacing: var(--tracking-display);
    line-height: var(--leading-tight);
    text-wrap: balance;
  }
  .where {
    max-width: 24em;
    color: var(--media-ink-2);
    font-size: 1.1em;
    text-wrap: pretty;
  }
  strong {
    color: var(--media-ink);
    font-weight: var(--weight-semibold);
  }
  .pin {
    display: flex;
    gap: 0.16em;
    margin-block: 0.1em;
    font-size: 6.4em;
    font-weight: var(--weight-bold);
    letter-spacing: var(--tracking-display);
    line-height: 1;
  }
  /* A PIN the PC turned down or that ran out. */
  .pin.spent {
    color: var(--media-idle);
    text-decoration: line-through;
  }
  .waiting {
    display: flex;
    align-items: center;
    gap: 0.6em;
    color: var(--media-ink-2);
  }
  .pulse {
    width: 0.6em;
    height: 0.6em;
    border-radius: 50%;
    background: var(--media-ok);
    animation: breathe var(--pulse-duration) var(--ease-standard) infinite alternate;
  }
  @keyframes breathe {
    to {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .pulse {
      animation: none;
    }
  }
  .error {
    max-width: 24em;
    color: var(--media-danger);
  }
  .device {
    color: var(--media-idle);
    font-size: 0.8em;
  }
  .device strong {
    color: var(--media-ink-2);
  }
  .action {
    min-width: 9em;
    min-height: max(44px, 2.8em);
    padding: 0.5em 1.4em;
    border: 0;
    border-radius: var(--radius);
    background: var(--media-accent);
    color: var(--media-accent-ink);
    font: inherit;
    font-weight: var(--weight-semibold);
    cursor: pointer;
  }
  .action:focus {
    outline: 3px solid var(--media-focus);
    outline-offset: 4px;
  }
  .stone {
    width: 100%;
    height: 72vh;
    border-radius: var(--radius-xl);
    object-fit: cover;
  }
  @media (max-width: 900px) {
    .pair {
      grid-template-columns: minmax(0, 1fr);
    }
    .stone {
      display: none;
    }
    h1 {
      font-size: 1.8em;
    }
    .pin {
      font-size: 4.6em;
    }
  }
</style>
