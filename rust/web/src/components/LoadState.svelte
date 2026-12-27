<script lang="ts">
  import FailureText from './FailureText.svelte';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  /** `slow`: why a first load can take a while, shown once it has run past a few seconds. */
  let { error, what, stale = false, slow, onretry }: {
    error: string;
    what: string;
    stale?: boolean;
    slow?: string;
    onretry: () => Promise<void>;
  } = $props();
  let retrying = $state(false);
  let lingering = $state(false);
  $effect(() => {
    lingering = false;
    if (error || !slow) return;
    const timer = setTimeout(() => (lingering = true), 3000);
    return () => clearTimeout(timer);
  });

  async function retry() {
    if (retrying) return;
    retrying = true;
    try {
      await onretry();
    } finally {
      retrying = false;
    }
  }
</script>

{#if error}
  <div class="notice danger failure" role="alert">
    <Icon name="alert" size={18} />
    <div class="words">
      <FailureText title={stale ? `Could not refresh ${what}, so the previous information is still shown.` : `Could not load ${what}.`} detail={error} />
    </div>
    <Button size="sm" busy={retrying} onclick={retry}>Retry<span class="visually-hidden"> {what}</span></Button>
  </div>
{:else}
  <p class="muted loading" role="status">Loading {what}…{#if lingering}{' '}{slow}{/if}</p>
{/if}

<style>
  .failure {
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
  }
  .failure :global(svg) {
    margin: 0;
    color: var(--danger);
  }
  .words {
    flex: 1 1 200px;
    min-width: 0;
  }
  /* On a surface the sign and the words are enough: no box in a box. */
  :global(:is(.surface, .disclosure.card)) .failure {
    padding: 0;
    background: none;
  }
  .loading {
    font-size: var(--text-sm);
  }
</style>
