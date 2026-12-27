<script lang="ts">
  import { onDestroy } from 'svelte';
  import { clipDownloadUrl, clipVideoUrl, type ClipSummary } from '../../lib/api';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import { clipName } from './dvr-view';

  const maximumShareBytes = 256 * 1024 * 1024;
  let { clip }: { clip: ClipSummary } = $props();
  let open = $state(false);
  let loading = $state(false);
  let ready = $state<File | null>(null);
  let request: AbortController | undefined;
  const title = $derived(clipName(clip));

  function reset() {
    request?.abort();
    request = undefined;
    ready = null;
    loading = false;
    open = false;
  }
  onDestroy(reset);

  async function send(file: File) {
    try {
      await navigator.share({ title, files: [file] });
      reset();
    } catch (error) {
      if (error instanceof DOMException && error.name === 'AbortError') return reset();
      ready = null;
      open = true;
    }
  }

  async function share() {
    // Share only the selected recording. A link contains a private host
    // address and needs the owner's session, so it never leaves the console.
    if (!navigator.share || !navigator.canShare || !Number.isSafeInteger(clip.size_bytes) ||
        clip.size_bytes < 1 || clip.size_bytes > maximumShareBytes) {
      open = true;
      return;
    }
    const controller = new AbortController();
    request = controller;
    loading = true;
    try {
      const result = await fetch(clipVideoUrl(clip.id), { signal: controller.signal, mode: 'same-origin', redirect: 'error' });
      // The clip could have disappeared or changed while the page was open.
      if (result.status !== 200 || result.headers.get('content-type')?.split(';')[0] !== 'video/mp4'
          || Number(result.headers.get('content-length')) !== clip.size_bytes) {
        await result.body?.cancel();
        throw new Error();
      }
      const blob = await result.blob();
      if (controller.signal.aborted) return;
      if (blob.size !== clip.size_bytes) throw new Error();
      const file = new File([blob], `clip-${clip.created_unix_ms}.mp4`, { type: 'video/mp4' });
      if (!navigator.canShare({ files: [file] })) {
        open = true;
      } else if (navigator.userActivation?.isActive !== false) {
        await send(file);
      } else {
        // A long download can outlive the click. Let the player open the
        // native share sheet with another press, without downloading twice.
        ready = file;
        open = true;
      }
    } catch {
      if (!controller.signal.aborted) open = true;
    } finally {
      loading = false;
    }
  }
</script>

<Button size="sm" busy={loading} onclick={share}>Share</Button>
<Dialog bind:open size="sm" title="Share clip" onclose={reset}>
  <p>{ready ? 'The clip is ready to share.' : 'Download this clip to share it from your device.'}</p>
  {#snippet actions()}
    <Button onclick={reset}>Cancel</Button>
    {#if ready}
      <Button variant="primary" onclick={() => ready && send(ready)}>Share</Button>
    {:else}
      <Button variant="primary" icon="download" href={clipDownloadUrl(clip.id)}>Download</Button>
    {/if}
  {/snippet}
</Dialog>
