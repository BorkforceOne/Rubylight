<script lang="ts">
  /** Who is at the desktop: the one who controls it and everyone who watches. */
  import { linuxHost } from '../lib/platform';
  import WorkButton from './WorkButton.svelte';
  import WorkPanel from './WorkPanel.svelte';
  import type { WorkAudienceMember } from '../lib/webrtc/work';

  let {
    audience,
    canManage = false,
    sharingDesktop = false,
    onremove,
    onrevoke,
    onclose,
  }: {
    audience: WorkAudienceMember[];
    canManage?: boolean;
    sharingDesktop?: boolean;
    onremove: (member: WorkAudienceMember) => void;
    onrevoke: (member: WorkAudienceMember) => void;
    onclose: () => void;
  } = $props();

  const controller = $derived(audience.find((m) => m.role === 'controller') ?? null);
  const viewers = $derived(audience.filter((m) => m.role === 'viewer'));

  const PATHS: Readonly<Record<string, string>> = { lan: 'Local network', wan: 'Internet' };

  /** What is known about someone, on one line. */
  function facts(member: WorkAudienceMember): string {
    return [member.role === 'controller' ? 'In control' : member.presentationLabel && `Sees ${member.presentationLabel}`, PATHS[member.path ?? '']]
      .filter(Boolean)
      .join(' · ');
  }
</script>

<WorkPanel title="People" closeLabel="Close people" {onclose}>
  {#if sharingDesktop && viewers.length > 0}
    <p class="notice warn" role="status">
      {#if linuxHost}
        Viewers see the entire private desktop, including prompts.
      {:else}
        {viewers.length === 1 ? 'Someone sees' : `${viewers.length} people see`} the whole desktop. Password prompts stay hidden from them.
      {/if}
    </p>
  {/if}

  <ul class="rows">
    {#if controller}
      <li>
        <div class="what">
          <bdi class="name">{controller.name}</bdi>
          <span class="fact">{facts(controller)}</span>
        </div>
      </li>
    {/if}
    {#each viewers as viewer (viewer.id)}
      <li>
        <div class="what">
          <bdi class="name">{viewer.name}</bdi>
          <span class="fact">{facts(viewer)}</span>
        </div>
        {#if canManage}
          <div class="buttons">
            <WorkButton onclick={() => onremove(viewer)}>Remove<span class="visually-hidden">{` ${viewer.name}`}</span></WorkButton>
            <WorkButton variant="danger" onclick={() => onrevoke(viewer)}>Revoke<span class="visually-hidden">{` ${viewer.name}`}</span></WorkButton>
          </div>
        {/if}
      </li>
    {/each}
  </ul>
  {#if viewers.length === 0}
    <p class="quiet">{controller ? 'Nobody else is watching.' : 'Nobody is here right now.'}</p>
  {:else if canManage}
    <p class="fact">Remove ends someone’s visit. Revoke also takes away their access.</p>
  {/if}
</WorkPanel>
