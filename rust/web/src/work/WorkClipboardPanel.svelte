<script lang="ts">
  /**
   * Text and pictures between this device's clipboard and the workstation's. Each move is a press
   * here: the page never reads this device's clipboard by itself.
   */
  import WorkButton from './WorkButton.svelte';
  import WorkPanel from './WorkPanel.svelte';
  import {
    ALLOWED_CLIPBOARD_IMAGE_MIMES,
    formatTransferBytes,
    transcodeClipboardImageToPng,
    type EffectiveWorkCapabilities,
    type WorkBrowserCapabilities,
    type WorkClipboardImage,
  } from '../lib/webrtc/work';

  let {
    capabilities,
    browserCaps,
    attachmentToken = 0,
    attachmentSignal = null,
    receivedText = '',
    receivedImage = null,
    statusMessage = '',
    onsendtext,
    onsendimage,
    onrequesttext,
    onrequestimage,
    onclose,
  }: {
    capabilities: EffectiveWorkCapabilities;
    browserCaps: WorkBrowserCapabilities;
    attachmentToken?: number;
    attachmentSignal?: AbortSignal | null;
    receivedText?: string;
    receivedImage?: WorkClipboardImage | null;
    statusMessage?: string;
    onsendtext: (text: string) => Promise<void> | void;
    onsendimage: (mime: string, bytes: Uint8Array) => Promise<void> | void;
    onrequesttext: () => Promise<void> | void;
    onrequestimage: () => Promise<void> | void;
    onclose: () => void;
  } = $props();

  const uid = $props.id();

  let draftText = $state('');
  let localFeedback = $state('');
  let localError = $state('');
  let busy = $state(false);
  let imageInput = $state<HTMLInputElement>();
  let syncedToken = -1;

  $effect(() => {
    if (attachmentToken !== syncedToken) {
      syncedToken = attachmentToken;
      draftText = '';
      localFeedback = '';
      localError = '';
      busy = false;
    }
  });

  function isTokenActive(token: number, signal: AbortSignal | null): boolean {
    return token === attachmentToken && !signal?.aborted;
  }

  const canWrite = $derived(capabilities.clipboardWrite);
  const canRead = $derived(capabilities.clipboardRead);
  const canImage = $derived(capabilities.clipboardImage === true);
  const receivedImageUrl = $derived(
    receivedImage && receivedImage.mime === 'image/png' && receivedImage.dataBase64
      ? `data:image/png;base64,${receivedImage.dataBase64}`
      : '',
  );

  async function handleSendDraftText() {
    localError = '';
    localFeedback = '';
    if (!canWrite || !draftText) return;
    const token = attachmentToken;
    const signal = attachmentSignal;
    const text = draftText;
    busy = true;
    try {
      await onsendtext(text);
      if (!isTokenActive(token, signal)) return;
      localFeedback = `Sent ${text.length} characters.`;
    } catch (error) {
      if (!isTokenActive(token, signal)) return;
      localError = error instanceof Error ? error.message : String(error);
    } finally {
      if (isTokenActive(token, signal)) busy = false;
    }
  }

  async function handlePasteBrowserText() {
    localError = '';
    localFeedback = '';
    if (!canWrite) return;
    if (typeof navigator === 'undefined' || !navigator.clipboard?.readText) {
      localError = 'This browser wants you to paste into the box yourself. Press Ctrl+V there.';
      return;
    }
    const token = attachmentToken;
    const signal = attachmentSignal;
    busy = true;
    try {
      let text: string;
      try {
        text = await navigator.clipboard.readText();
      } catch {
        if (!isTokenActive(token, signal)) return;
        localError = 'The browser did not allow it. Press Ctrl+V in the box instead.';
        return;
      }
      if (!isTokenActive(token, signal)) return;
      draftText = text;
      await onsendtext(text);
      if (!isTokenActive(token, signal)) return;
      localFeedback = 'Sent.';
    } catch (error) {
      if (!isTokenActive(token, signal)) return;
      localError = error instanceof Error ? error.message : String(error);
    } finally {
      if (isTokenActive(token, signal)) busy = false;
    }
  }

  async function sendImageBlob(blob: Blob, token = attachmentToken, signal = attachmentSignal) {
    localError = '';
    localFeedback = '';
    if (!canWrite || !canImage || !isTokenActive(token, signal)) return;
    busy = true;
    try {
      const { bytes } = await transcodeClipboardImageToPng(blob);
      if (!isTokenActive(token, signal)) return;
      await onsendimage('image/png', bytes);
      if (!isTokenActive(token, signal)) return;
      localFeedback = `Sent the picture (${formatTransferBytes(bytes.byteLength)}).`;
    } catch (error) {
      if (!isTokenActive(token, signal)) return;
      localError = error instanceof Error ? error.message : String(error);
    } finally {
      if (isTokenActive(token, signal)) busy = false;
    }
  }

  async function handlePasteBrowserImage() {
    localError = '';
    localFeedback = '';
    if (!canWrite || !canImage) return;
    if (typeof navigator === 'undefined' || typeof navigator.clipboard?.read !== 'function') {
      localError = 'This browser cannot do that. Press Ctrl+V in the box, or choose a picture.';
      return;
    }
    const token = attachmentToken;
    const signal = attachmentSignal;
    busy = true;
    try {
      let items: ClipboardItems;
      try {
        items = await navigator.clipboard.read();
      } catch {
        if (!isTokenActive(token, signal)) return;
        localError = 'The browser did not allow it. Press Ctrl+V in the box, or choose a picture.';
        return;
      }
      if (!isTokenActive(token, signal)) return;
      for (const item of items) {
        const mime = item.types.find((type) => ALLOWED_CLIPBOARD_IMAGE_MIMES.has(type.toLowerCase()));
        if (mime) {
          const blob = await item.getType(mime);
          if (!isTokenActive(token, signal)) return;
          await sendImageBlob(blob, token, signal);
          return;
        }
      }
      if (!isTokenActive(token, signal)) return;
      localError = 'There is no PNG, JPEG or WebP picture on your clipboard.';
    } catch (error) {
      if (!isTokenActive(token, signal)) return;
      localError = error instanceof Error ? error.message : String(error);
    } finally {
      if (isTokenActive(token, signal)) busy = false;
    }
  }

  function handleDraftPaste(event: ClipboardEvent) {
    if (!canWrite || !canImage) return;
    const items = event.clipboardData?.items;
    if (!items) return;
    const token = attachmentToken;
    const signal = attachmentSignal;
    for (const item of items) {
      if (item.kind === 'file' && ALLOWED_CLIPBOARD_IMAGE_MIMES.has(item.type.toLowerCase())) {
        const file = item.getAsFile();
        if (file) {
          event.preventDefault();
          void sendImageBlob(file, token, signal);
          return;
        }
      }
    }
  }

  async function handleImagePicked(event: Event & { currentTarget: HTMLInputElement }) {
    const input = event.currentTarget;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    await sendImageBlob(file, attachmentToken, attachmentSignal);
  }

  async function handleRequestText() {
    localError = '';
    localFeedback = '';
    if (!canRead) return;
    const token = attachmentToken;
    const signal = attachmentSignal;
    busy = true;
    try {
      await onrequesttext();
    } catch (error) {
      if (!isTokenActive(token, signal)) return;
      localError = error instanceof Error ? error.message : String(error);
    } finally {
      if (isTokenActive(token, signal)) busy = false;
    }
  }

  async function handleRequestImage() {
    localError = '';
    localFeedback = '';
    if (!canRead || !canImage) return;
    const token = attachmentToken;
    const signal = attachmentSignal;
    busy = true;
    try {
      await onrequestimage();
    } catch (error) {
      if (!isTokenActive(token, signal)) return;
      localError = error instanceof Error ? error.message : String(error);
    } finally {
      if (isTokenActive(token, signal)) busy = false;
    }
  }

  async function handleCopyReceivedText() {
    localError = '';
    localFeedback = '';
    if (!receivedText) return;
    if (typeof navigator === 'undefined' || !navigator.clipboard?.writeText) {
      localError = 'This browser cannot do that. Select the text and copy it.';
      return;
    }
    const token = attachmentToken;
    const signal = attachmentSignal;
    try {
      await navigator.clipboard.writeText(receivedText);
      if (!isTokenActive(token, signal)) return;
      localFeedback = 'Copied to this device.';
    } catch {
      if (!isTokenActive(token, signal)) return;
      localError = 'The browser did not allow it. Select the text and copy it.';
    }
  }

  async function handleCopyReceivedImage() {
    localError = '';
    localFeedback = '';
    if (!receivedImage || receivedImage.bytes.byteLength === 0) return;
    if (
      typeof navigator === 'undefined' ||
      typeof navigator.clipboard?.write !== 'function' ||
      typeof ClipboardItem === 'undefined'
    ) {
      localError = 'This browser cannot copy pictures. Save it instead.';
      return;
    }
    const token = attachmentToken;
    const signal = attachmentSignal;
    try {
      // Construct Blob directly from already-decoded bytes — never call fetch(data:...),
      // which violates production CSP (`connect-src 'self'`).
      const copy = new Uint8Array(receivedImage.bytes.byteLength);
      copy.set(receivedImage.bytes);
      const blob = new Blob([copy.buffer], { type: 'image/png' });
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
      if (!isTokenActive(token, signal)) return;
      localFeedback = 'Copied to this device.';
    } catch {
      if (!isTokenActive(token, signal)) return;
      localError = 'The browser did not allow it. Save the picture instead.';
    }
  }

  function handleSaveReceivedImage() {
    if (!receivedImage || !receivedImageUrl) return;
    const anchor = document.createElement('a');
    anchor.href = receivedImageUrl;
    anchor.download = 'work-clipboard.png';
    anchor.click();
    localFeedback = 'Saved as work-clipboard.png.';
  }
</script>

<WorkPanel title="Clipboard" closeLabel="Close clipboard" lead="Nothing is read or sent until you press a button." {onclose}>
  {#if localError}
    <p class="notice danger" role="alert">{localError}</p>
  {:else if localFeedback || statusMessage}
    <p class="said" role="status">{localFeedback || statusMessage}</p>
  {/if}

  {#if canWrite}
    <section aria-labelledby="{uid}-send">
      <h3 id="{uid}-send">To the private desktop</h3>
      <textarea
        class="textarea"
        rows="3"
        aria-label="Text to send"
        bind:value={draftText}
        onpaste={handleDraftPaste}
        placeholder={canImage ? 'Type, or paste text or a picture' : 'Type, or paste text'}
      ></textarea>
      <div class="buttons">
        <WorkButton variant="primary" disabled={busy || !draftText} onclick={() => void handleSendDraftText()}>Send text</WorkButton>
        {#if browserCaps.clipboardRead}
          <WorkButton disabled={busy} onclick={() => void handlePasteBrowserText()}>Send copied text</WorkButton>
        {/if}
        {#if canImage}
          {#if browserCaps.clipboardImageRead}
            <WorkButton disabled={busy} onclick={() => void handlePasteBrowserImage()}>Send copied picture</WorkButton>
          {/if}
          <WorkButton disabled={busy} onclick={() => imageInput?.click()}>Choose picture…</WorkButton>
          <input
            bind:this={imageInput}
            class="visually-hidden"
            type="file"
            accept="image/png,image/jpeg,image/webp"
            tabindex="-1"
            aria-label="Picture for the private desktop’s clipboard"
            onchange={handleImagePicked}
          />
        {/if}
      </div>
    </section>
  {/if}

  {#if canRead}
    <section aria-labelledby="{uid}-recv">
      <h3 id="{uid}-recv">From the private desktop</h3>
      <div class="buttons">
        <WorkButton disabled={busy} onclick={() => void handleRequestText()}>Get text</WorkButton>
        {#if canImage}
          <WorkButton disabled={busy} onclick={() => void handleRequestImage()}>Get picture</WorkButton>
        {/if}
      </div>

      {#if receivedText}
        <figure>
          <pre>{receivedText}</pre>
          <figcaption>
            <span class="fact">{receivedText.length} characters</span>
            <WorkButton variant="ghost" icon="copy" onclick={() => void handleCopyReceivedText()}>Copy text</WorkButton>
          </figcaption>
        </figure>
      {/if}

      {#if receivedImage && receivedImageUrl}
        <figure>
          <img src={receivedImageUrl} alt="On the private desktop’s clipboard" />
          <figcaption>
            <span class="fact">{formatTransferBytes(receivedImage.byteLength)}</span>
            {#if browserCaps.clipboardImageWrite}
              <WorkButton variant="ghost" icon="copy" onclick={() => void handleCopyReceivedImage()}>Copy picture</WorkButton>
            {/if}
            <WorkButton variant="ghost" icon="download" onclick={handleSaveReceivedImage}>Save</WorkButton>
          </figcaption>
        </figure>
      {/if}
    </section>
  {/if}
</WorkPanel>

<style>
  .said {
    color: var(--ink-2);
    line-height: var(--leading-snug);
  }
  .textarea {
    font-family: inherit;
    font-size: var(--text);
  }
  figure {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    margin: 0;
  }
  figcaption {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
  }
  figcaption .fact {
    flex: 1;
  }
  pre {
    max-height: 9rem;
    margin: 0;
    padding: var(--space-3);
    overflow: auto;
    border-radius: var(--radius);
    background: var(--sunken);
    line-height: var(--leading-snug);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  img {
    display: block;
    max-width: 100%;
    max-height: 12rem;
    object-fit: contain;
    border-radius: var(--radius-sm);
  }
</style>
