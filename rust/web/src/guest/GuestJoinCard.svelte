<script lang="ts" module>
  import type { Permission } from '../lib/webrtc/guest';

  /** What an invite lets its guest do, as the page's badge says it. */
  export const PERMISSION_TEXT: Readonly<Record<Permission, string>> = {
    view: 'View only',
    controller: 'Controller',
    'controller-keyboard-mouse': 'Controller, keyboard and mouse',
  };
</script>

<script lang="ts">
  /**
   * The guest page until the picture plays: the name the host will see, a calm wait while the host
   * is not streaming, and a plain sentence when the stream stopped or the link opens nothing any more.
   *
   * It shows what the host said, never a browser's WebRTC error: that one goes under "Details".
   */
  import AuthLayout from '../components/AuthLayout.svelte';
  import Button from '../components/Button.svelte';
  import Field from '../components/Field.svelte';
  import Input from '../components/Input.svelte';
  import type { Ending } from '../lib/webrtc/guest';

  let {
    phase,
    name = $bindable(),
    waiting = '',
    ended = null,
    permission = null,
    onjoin,
    onleave,
  }: {
    phase: 'incomplete' | 'name' | 'joining' | 'waiting' | 'ended';
    /** The guest's name, as typed. */
    name?: string | number | null;
    /** What the host said while it does not stream. */
    waiting?: string;
    ended?: Ending | null;
    /** What the invite allowed when the host last offered the stream; unknown before that. */
    permission?: Permission | null;
    onjoin: () => void;
    onleave: () => void;
  } = $props();

  /** A browser's own error text follows the page's sentence after a colon; the card shows the sentence. */
  const browserFault = $derived(ended?.code === 'browser' ? ended.message.split(': ') : null);

  function submit(event: SubmitEvent) {
    event.preventDefault();
    onjoin();
  }
</script>

<AuthLayout art nested>
  {#if phase === 'incomplete'}
    <header>
      <h1>This invite link is incomplete</h1>
      <p>The part after <code>#</code> is missing or cut short. Ask the host to send the link again.</p>
    </header>
  {:else if phase === 'name'}
    <header>
      <h1>Join the stream</h1>
      <p>You’re invited to a game on someone’s PC. The host sees the name you pick.</p>
    </header>
    <form onsubmit={submit}>
      <Field label="Your name" id="guest-name" hint={String(name ?? '').trim() ? undefined : 'Enter a name to join.'}>
        <Input id="guest-name" bind:value={name} maxlength={32} autocomplete="nickname" required />
      </Field>
      <Button variant="primary" type="submit" icon="play" disabled={!String(name ?? '').trim()}>Join</Button>
    </form>
  {:else if phase === 'joining'}
    <header>
      <span class="beacon" aria-hidden="true"></span>
      <h1 role="status">Joining…</h1>
    </header>
    <div><Button onclick={onleave}>Cancel</Button></div>
  {:else if phase === 'waiting'}
    <header>
      <span class="beacon" aria-hidden="true"></span>
      <h1>Waiting for the host</h1>
      <p role="status">{waiting || 'The host is not streaming right now. This page joins when the stream starts.'}</p>
      {#if permission}<p class="can">Your part: <strong>{PERMISSION_TEXT[permission] ?? permission}</strong></p>{/if}
    </header>
    <div><Button onclick={onleave}>Leave</Button></div>
  {:else if ended}
    <header>
      <h1>{ended.code === 'left' ? 'You left' : ended.final ? 'This link no longer works' : 'The stream stopped'}</h1>
      <p role="alert">{browserFault ? `${browserFault[0]}. Try another browser, or update this one.` : ended.message}</p>
    </header>
    {#if browserFault && browserFault.length > 1}
      <details>
        <summary>Details</summary>
        <p class="muted">{browserFault.slice(1).join(': ')}</p>
      </details>
    {/if}
    {#if !ended.final}<div><Button variant="primary" icon="refresh" onclick={onjoin}>Join again</Button></div>{/if}
  {/if}
</AuthLayout>

<style>
  header {
    display: grid;
    justify-items: start;
  }
  h1 {
    text-wrap: balance;
  }
  code {
    padding: 0 var(--space-1);
    border-radius: var(--radius-xs);
    background: var(--media-panel-raised);
  }
  .can {
    margin-top: var(--space-3);
    color: var(--media-idle);
    font-size: var(--text-sm);
  }
  .can strong {
    color: var(--media-ink-2);
    font-weight: var(--weight-medium);
  }
  details p {
    margin-top: var(--space-2);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }
  /* A calm beacon while the page waits: one dot, a ring that opens around it. Still under reduced motion. */
  .beacon {
    position: relative;
    width: 12px;
    height: 12px;
    margin: var(--space-3) var(--space-3) var(--space-5);
    border-radius: 50%;
    background: var(--media-accent-text);
  }
  .beacon::after {
    content: '';
    position: absolute;
    inset: -12px;
    border: 1.5px solid var(--media-accent-text);
    border-radius: 50%;
    opacity: 0.5;
    animation: ring calc(var(--pulse-duration) * 1.5) var(--ease-standard) infinite;
  }
  @keyframes ring {
    from {
      opacity: 0.7;
      transform: scale(0.4);
    }
    to {
      opacity: 0;
      transform: scale(1.4);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .beacon::after {
      animation: none;
    }
  }
</style>
