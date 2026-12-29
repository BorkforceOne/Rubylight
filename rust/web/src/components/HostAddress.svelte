<script lang="ts">
  import CopyButton from './CopyButton.svelte';

  let { address }: { address: string } = $props();
</script>

<span class="address" role="group" aria-label={address}>
  <bdi class="num" dir="ltr">{address}</bdi>
  <CopyButton value={address} label="Copy address" what="the address" />
</span>

<style>
  .address {
    display: inline-flex;
    max-width: 100%;
    vertical-align: middle;
    align-items: center;
    gap: 2px;
    overflow-wrap: anywhere;
  }
</style>
