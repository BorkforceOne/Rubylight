<script lang="ts">
  // The caller supplies the one recovery action. Keep the PC's original reply
  // available for support, outside the sentence a player reads first.
  let { title, detail }: { title?: string; detail?: string } = $props();
</script>

<div class="failure-text">
  {#if title}<span>{title}</span>{/if}
  {#if detail && detail !== title}
    {#key detail}
      <details>
        <summary>Details</summary>
        <div class="detail" dir="auto">{detail}</div>
      </details>
    {/key}
  {/if}
</div>

<style>
  .failure-text {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  summary {
    width: fit-content;
    cursor: pointer;
    padding-block: var(--space-1);
    color: inherit;
    text-decoration: underline;
    text-underline-offset: 0.18em;
  }
  .detail {
    max-height: 12em;
    overflow: auto;
    white-space: pre-wrap;
    user-select: text;
  }
</style>
