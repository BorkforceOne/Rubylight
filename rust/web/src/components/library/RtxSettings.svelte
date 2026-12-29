<script lang="ts">
  // The app's NVIDIA image enhancements: RTX HDR and RTX Video enhancement.
  // Shown on a PC with an NVIDIA graphics card. Without the NVIDIA components
  // it says where to download them; a feature this PC does not offer says why
  // instead of showing its controls.
  import Banner from '../Banner.svelte';
  import Field from '../Field.svelte';
  import TristateField from '../TristateField.svelte';
  import NumberField from './NumberField.svelte';
  import { rtxVideoIntensityLevel } from '../settings/values';
  import type { NvidiaEnhancements } from '../../lib/api';
  import { link } from '../../lib/router.svelte';
  import type { AppDraft } from './draft.svelte';

  let { draft, offered }: { draft: AppDraft; offered: NvidiaEnhancements } = $props();

  const uid = $props.id();
  const RTX_VIDEO_LEVELS = [
    { value: '0', label: 'Off' },
    { value: '25', label: 'Level 1 (Low)' },
    { value: '50', label: 'Level 2 (Medium)' },
    { value: '75', label: 'Level 3 (High)' },
    { value: '100', label: 'Level 4 (Ultra)' },
  ] as const;

  const rawIntensity = $derived(draft.number('rtx-video-intensity'));
  const selected = $derived(rawIntensity === undefined ? '' : rtxVideoIntensityLevel(rawIntensity));
  const intensityError = $derived(draft.numberError('rtx-video-intensity'));
  const intensityKnown = $derived(
    selected === '' || RTX_VIDEO_LEVELS.some((option) => option.value === selected),
  );
  const intensityHint = $derived(
    draft.tristate('rtx-video') === 'on' && selected === '0'
      ? 'Strength is Off, so RTX Video enhancement will not run for this app.'
      : 'NVIDIA RTX Video quality tier (Levels 1 to 4); Off leaves the picture unchanged.',
  );
</script>

<div class="rtx">
  {#if !offered.component.installed}
    <Banner tone="info" title="Needs the NVIDIA components">
      Download them in <a href="/settings/picture#integrations" use:link>Settings › Picture › Integrations</a>; RTX HDR and RTX
      Video enhancement show here once they are installed.
    </Banner>
  {:else}
    <section aria-labelledby="{uid}-hdr">
      <h3 id="{uid}-hdr">RTX HDR</h3>
      {#if offered.rtx_hdr}
        <TristateField
          label="RTX HDR"
          id="{uid}-hdr-on"
          hint="Converts SDR games to HDR when streaming in HDR (adds GPU load on every frame)."
          bind:value={() => draft.tristate('rtx-hdr'), (value) => draft.setTristate('rtx-hdr', value)}
        />
        <div class="numbers">
          <NumberField {draft} key="rtx-hdr-sdr-brightness" label="SDR brightness" hint="Boosts SDR brightness (0 to 100; 0 is unchanged)." placeholder="Host setting" />
          <NumberField {draft} key="rtx-hdr-contrast" label="Contrast" hint="−100 to 100 (0 is neutral)." placeholder="Host setting" />
          <NumberField {draft} key="rtx-hdr-saturation" label="Saturation" hint="Color saturation, −100 to 100 (0 is neutral)." placeholder="Host setting" />
          <NumberField {draft} key="rtx-hdr-middle-gray" label="Middle gray" hint="Mid-tone brightness, 10 to 100 (higher is brighter)." placeholder="Host setting" />
        </div>
      {:else}
        <Banner tone="info" title="RTX HDR is unavailable on this PC">
          {offered.errors.rtx_hdr ?? 'The NVIDIA graphics card or driver does not offer it.'}
        </Banner>
      {/if}
    </section>

    <section aria-labelledby="{uid}-video">
      <h3 id="{uid}-video">RTX Video enhancement</h3>
      {#if offered.rtx_video}
        <TristateField
          label="RTX Video enhancement"
          id="{uid}-video-on"
          hint="Sharpens and cleans up the stream picture before encoding. Adds delay to every picture, more at higher resolutions."
          bind:value={() => draft.tristate('rtx-video'), (value) => draft.setTristate('rtx-video', value)}
        />
        <div class="numbers">
          <Field label="Strength" id="{uid}-video-intensity" hint={intensityHint} error={intensityError || undefined}>
            <select
              id="{uid}-video-intensity"
              class="select"
              value={selected}
              onchange={(event) => {
                const next = event.currentTarget.value;
                draft.setNumber('rtx-video-intensity', next === '' ? undefined : Number(next));
              }}
            >
              <option value="">Host setting</option>
              {#if !intensityKnown}
                <option value={selected}>Saved custom choice: {selected}</option>
              {/if}
              {#each RTX_VIDEO_LEVELS as option (option.value)}
                <option value={option.value}>{option.label}</option>
              {/each}
            </select>
          </Field>
          <NumberField {draft} key="rtx-video-scale" label="Processing scale" unit="%" hint="Model scale, 50 to 100 in 5% steps; lower reduces the delay and GPU load." placeholder="Host setting" />
        </div>
      {:else}
        <Banner tone="info" title="RTX Video enhancement is unavailable on this PC">
          {offered.errors.rtx_video ?? 'The NVIDIA graphics card or driver does not offer it.'}
        </Banner>
      {/if}
    </section>
    <p class="note">
      Empty fields use the host setting. Setting either to Off keeps it off even if a client asks for it. A contrast,
      saturation or middle gray set in the game’s NVIDIA driver profile wins over the one here.
    </p>
  {/if}
</div>

<style>
  .rtx {
    display: grid;
    gap: var(--space-5);
  }
  section {
    display: grid;
    gap: var(--space-4);
  }
  h3 {
    margin: 0;
    font-size: var(--text-sm);
  }
  .numbers {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 170px), 1fr));
    gap: var(--space-4) var(--space-5);
  }
  .note {
    font-size: var(--text-xs);
    color: var(--muted);
  }
</style>
