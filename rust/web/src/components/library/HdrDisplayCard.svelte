<script lang="ts">
  // For the few games that ask the graphics card, not Windows, for an HDR display: their HDR
  // option stays grey on a virtual one. Says what to do on this PC and does it with one click.
  import { api, type App } from '../../lib/api';
  import { failed, notify } from '../../lib/feedback.svelte';
  import Banner from '../Banner.svelte';
  import Button from '../Button.svelte';

  let { app, edited = false, onchanged }: {
    /** The game as the host saved it. */
    app: App;
    /** The form has unsaved edits, which the host's own save would leave behind. */
    edited?: boolean;
    onchanged: () => Promise<void>;
  } = $props();

  interface View { state: 'ready' | 'play' | 'connect'; display?: string }
  const view = $derived((app['hdr-display'] ?? null) as View | null);
  let busy = $state(false);

  async function apply(action: 'play' | 'undo') {
    const display = view?.display ?? 'the HDR display';
    busy = true;
    try {
      await api.apps.hdrDisplay(String(app.uuid), action);
      await onchanged();
      notify(action === 'play' ? `${app.name} plays on ${display} from its next start.` : `${app.name} uses the host's display settings again.`, 'ok');
    } catch (error) {
      failed(action === 'play' ? 'Choosing the HDR display failed' : 'Undoing the HDR display failed', error);
    } finally {
      busy = false;
    }
  }
</script>

{#if view}
  {#if view.state === 'ready'}
    <Banner tone="ok" title="Plays in HDR on {view.display}">
      Streams of this game show {view.display}, and its picture is read as HDR10. In the game, choose Fullscreen, then turn
      HDR on.
      {#snippet actions()}
        <Button {busy} disabled={edited} title={edited ? 'Save or discard your changes first' : undefined} onclick={() => apply('undo')}>
          Undo
        </Button>
      {/snippet}
    </Banner>
  {:else if view.state === 'play'}
    <Banner tone="info" title="This game only offers HDR on a real HDR display">
      On a virtual display its HDR option stays grey, whatever Windows says. {view.display} is a real HDR display: stream the
      game from there, in that display's resolution, and turn HDR on in the game.
      {#snippet actions()}
        <Button
          variant="primary"
          {busy}
          disabled={edited}
          title={edited ? 'Save or discard your changes first' : undefined}
          onclick={() => apply('play')}
        >
          Play it on {view.display}
        </Button>
      {/snippet}
    </Banner>
  {:else}
    <Banner tone="info" title="This game only offers HDR on a real HDR display">
      On a virtual display its HDR option stays grey, whatever Windows says, and no HDR display is connected to this PC's
      graphics card. Connect an HDR monitor or TV, or an HDMI or DisplayPort dummy plug that reports HDR, then open this page
      again. Without one, the game streams in SDR.
    </Banner>
  {/if}
{/if}
