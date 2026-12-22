<script lang="ts">
  import Select from '../Select.svelte';
  import { browserLanguage, chooseLanguage, chosenLanguage, LANGUAGES } from '../../lib/i18n';

  // The console's own language, beside the couch menu's. It belongs to this browser, as the theme does,
  // so it is no setting of the PC and takes effect at once: the page loads again in it.
  const name = (id: string) => LANGUAGES.find((language) => language.id === id)?.name ?? id;
  const options = [
    { value: '', label: `Browser’s language (${name(browserLanguage())})` },
    ...LANGUAGES.map((language) => ({ value: language.id, label: language.name })),
  ];
  let value = $state(chosenLanguage() ?? '');
</script>

<div class="setting">
  <div class="layout">
    <div class="text">
      <label class="label" for="console-language">Console language</label>
      <p class="description" id="console-language-description">Language of this console in this browser.</p>
    </div>
    <div class="control">
      <Select
        id="console-language"
        bind:value
        {options}
        describedby="console-language-description"
        onchange={(id) => chooseLanguage(id || null)}
      />
    </div>
  </div>
</div>

<style>
  /* The same row as a setting's (SettingRow.svelte): words left, the control right. */
  .setting {
    container: language / inline-size;
    min-width: 0;
  }
  .layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(250px, var(--setting-control-compact, 36%));
    align-items: center;
    gap: var(--space-1-5) var(--space-6);
    padding: var(--space-4) var(--inset);
  }
  .text {
    display: grid;
    gap: 3px;
    min-width: 0;
  }
  .label {
    min-height: 22px;
    font-weight: var(--weight-semibold);
    font-size: var(--text);
    line-height: 1.35;
  }
  .description {
    max-width: 68ch;
    font-size: var(--text-sm);
    line-height: 1.45;
    text-wrap: pretty;
    color: var(--muted);
  }
  .control {
    display: grid;
    min-width: 0;
  }
  @container language (max-width: 620px) {
    .layout {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
