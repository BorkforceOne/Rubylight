<script lang="ts">
  /**
   * Text for the PC, for a browser without a keyboard: the field brings up the phone's or TV's own
   * one. It sits at the top edge, where that keyboard leaves the game in sight, and like the dock it
   * is solid and never blurs the picture. The play and guest pages share it.
   */
  import { onMount } from 'svelte';
  import type { InputMessage } from '../lib/webrtc/input';
  import { MAX_TYPED_CHARS, TextQueue } from '../lib/webrtc/type-text';

  let {
    send,
    onclose,
    box = $bindable(),
  }: {
    /** Sends one message to the PC. */
    send: (message: InputMessage) => void;
    onclose: () => void;
    /** The panel's element, for the page's focus moves. */
    box?: HTMLElement;
  } = $props();

  let text = $state('');
  let field = $state<HTMLTextAreaElement>();
  const queue = new TextQueue((message) => send(message));

  function submit() {
    queue.text(text);
    text = '';
    field?.focus();
  }

  function keydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onclose();
    } else if (event.key === 'Enter' && !event.shiftKey && event.target === field) {
      event.preventDefault();
      if (text) submit();
      else queue.key('Enter');
    }
  }

  onMount(() => field?.focus());
</script>

<!-- A click beside the panel goes back to the game. -->
<button class="away" tabindex="-1" aria-hidden="true" onclick={onclose}></button>
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="panel" role="dialog" tabindex="-1" aria-label="Type on the PC" bind:this={box} onkeydown={keydown}>
  <textarea
    data-nav
    rows="2"
    maxlength={MAX_TYPED_CHARS}
    aria-label="Text for the PC"
    placeholder="Text for the PC"
    autocomplete="off"
    autocapitalize="none"
    spellcheck="false"
    bind:this={field}
    bind:value={text}
  ></textarea>
  <div class="actions">
    <button class="action primary" data-nav onclick={submit}>Send</button>
    <button class="action" data-nav onclick={() => queue.key('Enter')}>Enter</button>
    <button class="action" data-nav onclick={() => queue.key('Backspace')}>Backspace</button>
    <button class="action" data-nav onclick={onclose}>Back to game</button>
  </div>
</div>

<style>
  .away {
    position: absolute;
    inset: 0;
    z-index: var(--z-overlay);
    border: 0;
    background: none;
    cursor: default;
  }
  .panel {
    position: absolute;
    top: max(2vh, env(safe-area-inset-top));
    left: 50%;
    z-index: var(--z-overlay);
    display: grid;
    gap: 0.6em;
    box-sizing: border-box;
    width: min(40em, 94vw);
    padding: 0.9em;
    border-radius: var(--radius-xl);
    background: var(--media-panel);
    box-shadow: var(--media-edge), var(--media-shadow);
    color: var(--media-ink);
    transform: translateX(-50%);
  }
  textarea {
    box-sizing: border-box;
    width: 100%;
    min-height: 44px;
    margin: 0;
    padding: 0.5em 0.7em;
    border: 0;
    border-radius: var(--radius);
    background: var(--media-panel-raised);
    color: inherit;
    font: inherit;
    /* iOS zooms the page into a field smaller than 16 px. */
    font-size: max(16px, 0.9em);
    resize: none;
  }
  textarea::placeholder {
    opacity: 1;
    color: var(--media-idle);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5em;
  }
  .action {
    flex: 1 1 auto;
    min-height: max(44px, 2.6em);
    padding: 0.3em 0.9em;
    border: 0;
    border-radius: var(--radius);
    background: var(--media-control);
    color: inherit;
    font: inherit;
    font-size: 0.85em;
    font-weight: var(--weight-semibold);
    cursor: pointer;
  }
  .action:hover {
    background: var(--media-control-hover);
  }
  .primary {
    background: var(--media-accent);
    color: var(--media-accent-ink);
  }
  .primary:hover {
    background: var(--media-accent-strong);
  }
  textarea:focus,
  .action:focus {
    outline: 3px solid var(--media-focus);
    outline-offset: 2px;
  }
</style>
