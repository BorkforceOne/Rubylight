<script lang="ts">
  /**
   * The play page's question before another game takes the place of the running one: that game
   * quits on the PC. The way back comes first, so a second press of OK costs nobody their game.
   */
  let { next, running, onkeep, onreplace, onpause }: { next: string; running: string; onkeep: () => void; onpause?: (gesture: boolean) => void; onreplace: (gesture: boolean) => void } = $props();
</script>

<div class="question" role="group" aria-labelledby="replace-title" aria-describedby="replace-text">
  {#if onpause}
    <h1 id="replace-title">Play {next} while {running} is open?</h1>
    <p id="replace-text">Pause {running} to come back later. Quitting it loses unsaved progress.</p>
  {:else}
  <h1 id="replace-title">Quit {running} and start {next}?</h1>
  <p id="replace-text">The game quits on the PC and every stream ends. Unsaved progress may be lost.</p>
  {/if}
  <div class="actions">
    <button class="action" data-nav onclick={onkeep}>Back to games</button>
    {#if onpause}<button class="action" data-nav onclick={(event) => onpause?.(event.isTrusted)}>Pause and play</button>{/if}
    <button class="action danger" data-nav onclick={(event) => onreplace(event.isTrusted)}>Quit game</button>
  </div>
</div>

<style>
  .question {
    display: grid;
    gap: 0.9em;
    max-width: 34em;
  }
  h1 {
    margin: 0;
    font-size: 2.2em;
    letter-spacing: var(--tracking-display);
    line-height: var(--leading-tight);
    overflow-wrap: anywhere;
    text-wrap: balance;
  }
  p {
    margin: 0;
    color: var(--media-ink-2);
    font-size: 1.1em;
    text-wrap: pretty;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.7em;
    margin-top: 0.6em;
  }
  .action {
    min-width: 9em;
    min-height: max(44px, 2.8em);
    padding: 0.5em 1.4em;
    border: 0;
    border-radius: var(--radius);
    background: var(--media-control);
    color: var(--media-ink);
    font: inherit;
    font-weight: var(--weight-semibold);
    cursor: pointer;
  }
  .danger {
    color: var(--media-danger);
  }
  .action:hover {
    background: var(--media-control-hover);
  }
  .action:focus {
    outline: 3px solid var(--media-focus);
    outline-offset: 4px;
  }
  @media (max-width: 600px) {
    h1 {
      font-size: 1.6em;
    }
  }
</style>
