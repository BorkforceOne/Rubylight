<script lang="ts">
  /**
   * The play page when the PC does not answer or refuses: why, in the page's own words
   * (Play.svelte's `failed`), and one way on: Try again.
   */
  let { message, onretry }: { message: string; onretry: () => void } = $props();
</script>

<div class="fault">
  <h1>Can’t play right now</h1>
  <p role="alert">{message}</p>
  <div><button class="action" data-nav onclick={onretry}>Try again</button></div>
</div>

<style>
  .fault {
    display: grid;
    gap: 0.9em;
    max-width: 30em;
  }
  h1 {
    margin: 0;
    font-size: 2.4em;
    letter-spacing: var(--tracking-display);
    line-height: var(--leading-tight);
    text-wrap: balance;
  }
  p {
    margin: 0;
    color: var(--media-ink-2);
    font-size: 1.1em;
    text-wrap: pretty;
  }
  .action {
    min-width: 9em;
    min-height: max(44px, 2.8em);
    margin-top: 0.6em;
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
</style>
