<script lang="ts">
  import { onMount } from 'svelte';
  import { NO_ACCOUNT, accountLabel, accountText, readSteamAccounts, steamAccounts } from '../../lib/steam-accounts.svelte';

  let {
    id,
    value,
    onchange,
    inherit,
    describedby,
  }: {
    id: string;
    /** The stored account, `none`, or empty. */
    value: string;
    onchange: (value: string) => void;
    /** What applies while this layer sets nothing; absent on the host's own setting, which inherits from nobody. */
    inherit?: string;
    describedby?: string;
  } = $props();

  onMount(() => void readSteamAccounts());

  const list = $derived(steamAccounts.list ?? []);
  const known = $derived(value === '' || value === NO_ACCOUNT || list.some((account) => account.id === value));
  const chosen = $derived(list.find((account) => account.id === value));
  const note = $derived.by(() => {
    if (steamAccounts.problem) return steamAccounts.problem;
    if (chosen && !chosen.remembered) return 'Sign in to this account once in Steam on the PC, with Remember me on.';
    return '';
  });
</script>

<select
  {id}
  class="select"
  aria-describedby={[note && `${id}-steam`, describedby].filter(Boolean).join(' ') || undefined}
  onchange={(event) => onchange(event.currentTarget.value)}
>
  <option value="" selected={value === ''}>{inherit ?? 'Leave Steam as it is'}</option>
  {#if inherit !== undefined || value === NO_ACCOUNT}
    <option value={NO_ACCOUNT} selected={value === NO_ACCOUNT}>Leave Steam as it is</option>
  {/if}
  {#if !known}<option {value} selected>{accountText(value, steamAccounts.list)}</option>{/if}
  {#each list as account (account.id)}
    <option value={account.id} selected={account.id === value}>{accountLabel(account, list)}</option>
  {/each}
</select>
{#if note}<p class="note" id="{id}-steam">{note}</p>{/if}

<style>
  .note {
    flex: 1 1 100%;
    margin: 0;
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: var(--leading-snug);
  }
</style>
