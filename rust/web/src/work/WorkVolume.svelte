<script lang="ts">
  /** The desktop's volume: a slider and its value, in the bar and in the More menu. */
  let { volume = 1, muted = false, onchange }: { volume?: number; muted?: boolean; onchange?: (next: number) => void } = $props();

  const percent = $derived(muted ? 0 : Math.round(Math.max(0, Math.min(1, volume)) * 100));
</script>

<span class="volume">
  <input
    type="range"
    min="0"
    max="100"
    step="5"
    aria-label="Volume"
    value={percent}
    oninput={(e) => onchange?.(Number(e.currentTarget.value) / 100)}
  />
  <span class="num" aria-hidden="true">{percent}%</span>
</span>

<style>
  .volume {
    display: grid;
    grid-template-columns: minmax(4.5rem, 1fr) auto;
    align-items: center;
    gap: var(--space-2);
  }
  /* The level is a reading, not the thing to press, so it is ink. */
  input {
    width: 100%;
    min-width: 0;
    min-height: var(--control-height);
    margin: 0;
    accent-color: var(--ink);
    cursor: pointer;
  }
  .num {
    min-width: 2.6rem;
    color: var(--muted);
    font-size: var(--text-xs);
    text-align: end;
  }
</style>
