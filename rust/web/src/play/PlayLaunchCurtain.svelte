<script lang="ts">
  /**
   * The play page's launch curtain: shown while the host starts the game and negotiates the
   * WebRTC picture, and as a compact solid status pill while quitting. Solid media tokens only,
   * never `backdrop-filter`.
   */
  import Cover from '../components/library/Cover.svelte';

  let {
    title,
    cover = '',
    host = '',
    picture = '',
    status = '',
    curtain = true,
  }: {
    title: string;
    /** The game's art, when the page has it. */
    cover?: string;
    host?: string;
    picture?: string;
    status?: string;
    /** Full launch curtain before the first frame arrives; compact status pill otherwise. */
    curtain?: boolean;
  } = $props();
</script>

{#if curtain}
  <div class="curtain">
    <div class="art"><Cover name={title || 'Rubylight'} src={cover} /></div>
    <h2>{title || 'Starting game'}</h2>
    <p class="status" role="status">
      <span class="pulse" aria-hidden="true"></span>
      <span>{status || 'Starting…'}</span>
    </p>
    {#if host || picture}<p class="spec">{[host, picture].filter(Boolean).join(' · ')}</p>{/if}
  </div>
{:else if status}
  <p class="status floating" role="status">
    <span class="pulse" aria-hidden="true"></span>
    <span>{status}</span>
  </p>
{/if}

<style>
  .curtain {
    position: absolute;
    inset: 0;
    z-index: var(--z-raised);
    display: grid;
    align-content: center;
    justify-items: center;
    gap: 0.6em;
    box-sizing: border-box;
    padding: 5vh 5vw;
    background: var(--media-bg);
    color: var(--media-ink);
    text-align: center;
  }
  .art {
    width: min(11em, 40vw, 36vh);
    margin-bottom: 0.8em;
    text-align: start;
  }
  h2,
  p {
    margin: 0;
  }
  h2 {
    max-width: 18em;
    font-size: 2.2em;
    letter-spacing: var(--tracking-display);
    line-height: var(--leading-tight);
    overflow-wrap: anywhere;
    text-wrap: balance;
  }
  .spec {
    color: var(--media-idle);
    font-size: 0.75em;
    font-variant-numeric: tabular-nums;
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 0.6em;
    color: var(--media-ink-2);
  }
  .floating {
    position: absolute;
    top: 45%;
    inset-inline-start: 50%;
    z-index: var(--z-raised);
    padding: 0.6em 1.2em;
    border-radius: var(--radius-pill);
    background: var(--media-panel);
    box-shadow: var(--media-edge), var(--media-shadow);
    color: var(--media-ink);
    font-size: 0.85em;
    transform: translateX(-50%);
  }
  .pulse {
    flex: none;
    width: 0.6em;
    height: 0.6em;
    border-radius: var(--radius-pill);
    background: var(--media-accent-text);
    animation: breathe var(--pulse-duration) var(--ease-standard) infinite alternate;
  }
  @keyframes breathe {
    to {
      opacity: 0.3;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .pulse {
      animation: none;
    }
  }
</style>
