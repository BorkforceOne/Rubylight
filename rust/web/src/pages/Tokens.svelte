<script lang="ts">
  import { onMount, tick } from 'svelte';
  import PageHeader from '../components/PageHeader.svelte';
  import CreateToken from '../components/tokens/CreateToken.svelte';
  import TokenList from '../components/tokens/TokenList.svelte';
  import { api, type ApiToken } from '../lib/api';

  let tokens = $state<ApiToken[] | null>(null);
  let error = $state('');

  let create = $state<HTMLElement>();

  async function load() {
    const had = tokens?.length;
    try {
      tokens = (await api.tokens.list()).tokens;
      error = '';
      if (had && !tokens.length) {
        await tick();
        create?.querySelector('input')?.focus();
      }
    } catch (failure) {
      error = failure instanceof Error ? failure.message : String(failure);
    }
  }

  onMount(load);
</script>

<div class="page">
  <PageHeader title="API tokens" subtitle="Let a script use parts of Rubylight without your password." />
  <!-- Nothing to list yet: the page starts with making the first one. -->
  {#if error || tokens === null || tokens.length}<TokenList {tokens} {error} onchange={load} />{/if}
  <div bind:this={create}><CreateToken oncreated={load} /></div>
</div>

<style>
  .page {
    display: grid;
    gap: var(--space-5);
    min-width: 0;
  }
</style>
