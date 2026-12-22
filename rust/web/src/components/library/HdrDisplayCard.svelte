<script lang="ts">
  // For the few games that ask the graphics card, not Windows, for an HDR display: their HDR
  // option stays grey on a virtual one. Says what to do on this PC and does it with one click;
  // reading the picture as HDR10 is the second one, for once HDR is on in the game.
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

  interface View { state: 'ready' | 'play' | 'connect'; display?: string; hdr10?: boolean; undo?: boolean }
  type Action = 'play' | 'undo' | 'hdr10' | 'windows';
  const view = $derived((app['hdr-display'] ?? null) as View | null);
  let busy = $state(false);

  const unsaved = $derived(edited ? 'Save or discard your changes first' : undefined);

  async function apply(action: Action) {
    const display = view?.display ?? 'the HDR display';
    const done = {
      play: `${app.name} plays on ${display} from its next start.`,
      undo: `${app.name} uses its earlier display settings again.`,
      hdr10: `The picture of ${app.name} is read as HDR10.`,
      windows: `The picture of ${app.name} is read as Windows reports it.`,
    };
    const refused = {
      play: 'Choosing the HDR display failed',
      undo: 'Undoing the HDR display failed',
      hdr10: 'Reading the picture as HDR10 failed',
      windows: 'Reading the picture as Windows reports it failed',
    };
    busy = true;
    try {
      await api.apps.hdrDisplay(String(app.uuid), action);
      await onchanged();
      notify(done[action], 'ok');
    } catch (error) {
      failed(refused[action], error);
    } finally {
      busy = false;
    }
  }
</script>

{#if view}
  {#if view.state === 'ready'}
    <Banner tone="ok" title="Plays on {view.display}">
      {#if view.hdr10}
        Streams of this game show {view.display}, and its picture is read as HDR10. Keep HDR on in the game: with HDR off
        there, the stream is far too bright.
      {:else}
        Streams of this game show {view.display}. In the game, choose Fullscreen, then turn HDR on. If the stream looks washed
        out after that, read its picture as HDR10.
      {/if}
      {#snippet actions()}
        <Button {busy} disabled={edited} title={unsaved} onclick={() => apply(view.hdr10 ? 'windows' : 'hdr10')}>
          {view.hdr10 ? 'Read as Windows reports it' : 'Read as HDR10'}
        </Button>
        {#if view.undo}
          <Button {busy} disabled={edited} title={unsaved} onclick={() => apply('undo')}>Undo</Button>
        {/if}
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
          title={unsaved}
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
