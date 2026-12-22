<script lang="ts">
  /**
   * The facts on a folded group of settings, in words after its title: how many settings it
   * holds, how many differ from the default, how many wait to be saved.
   */
  let { count, customized = 0, unsaved = 0, invalid = 0 }: { count?: number; customized?: number; unsaved?: number; invalid?: number } = $props();
</script>

<span class="pills">
  {#if count !== undefined}<span class="pill">{count} {count === 1 ? 'setting' : 'settings'}</span>{/if}
  {#if customized}<span class="pill customized">{customized} customized</span>{/if}
  {#if unsaved}<span class="pill unsaved">{unsaved} unsaved</span>{/if}
  {#if invalid}<span class="pill invalid">{invalid} {invalid === 1 ? 'problem' : 'problems'}</span>{/if}
</span>

<style>
  .pills {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 var(--space-3);
  }
  .pill {
    color: var(--muted);
    font-size: var(--text-sm);
    font-weight: var(--weight-regular);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0;
    line-height: var(--leading-snug);
    white-space: nowrap;
  }
  .customized {
    color: var(--ink-2);
  }
  .unsaved {
    color: var(--ink);
    font-weight: var(--weight-medium);
  }
  .invalid {
    color: var(--danger);
    font-weight: var(--weight-medium);
  }
</style>
