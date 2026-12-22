<script lang="ts">
  import { onMount } from 'svelte';
  import PageHeader from '../components/PageHeader.svelte';
  import CreateToken from '../components/tokens/CreateToken.svelte';
  import TokenList from '../components/tokens/TokenList.svelte';
  import { api, type ApiToken } from '../lib/api';

  let tokens = $state<ApiToken[] | null>(null);
  let error = $state('');

  async function load() {
    try {
      tokens = (await api.tokens.list()).tokens;
      error = '';
    } catch (failure) {
      error = failure instanceof Error ? failure.message : String(failure);
    }
  }

  onMount(load);
</script>

<div class="page">
  <PageHeader title="API tokens" subtitle="Let a script use parts of Rubylight without your password." />
  <!-- Nothing to list yet: the page starts with making the first one. -->
  {#if error || tokens?.length}<TokenList {tokens} {error} onchange={load} />{/if}
  <CreateToken oncreated={load} />
</div>

<style>
  .page {
    display: grid;
    gap: var(--space-5);
    min-width: 0;
  }
</style>
