<script lang="ts">
  import Button from '../Button.svelte';
  import Field from '../Field.svelte';
  import Icon from '../Icon.svelte';
  import type { Config } from '../../lib/api';
  import { keepRowFocus } from '../../lib/design/focus';
  import { has, NOT_SETTINGS, toText, type Edits } from './values';

  let {
    keys,
    stored,
    edits,
    changes,
    isDescribed,
    onedit,
    onremove,
    onundo,
    adding = true,
  }: {
    /** Keys to list: stored or added here, not described by the schema. */
    keys: string[];
    stored: Config;
    edits: Edits;
    changes: Config;
    /** The schema has a setting for this key. */
    isDescribed: (key: string) => boolean;
    onedit: (key: string, value: string) => void;
    onremove: (key: string) => void;
    onundo: (key: string) => void;
    /** Show the form for adding a key (not while searching). */
    adding?: boolean;
  } = $props();

  const uid = $props.id();

  // A key marked for removal still shows what it held.
  const text = (key: string) => toText(has(edits, key) && edits[key] !== null ? edits[key] : stored[key]);

  let newKey = $state('');
  let newValue = $state('');
  let tried = $state(false);

  const keyError = $derived.by(() => {
    const key = newKey.trim();
    if (!key) return 'Enter a key.';
    if (!/^[A-Za-z0-9_]+$/.test(key)) return 'Use letters, digits and underscores only.';
    if (NOT_SETTINGS.has(key)) return 'This key is not a setting.';
    if (isDescribed(key)) return 'This key has its own setting. Search for it above.';
    if (keys.includes(key) || has(stored, key)) return 'This key is already listed.';
    return '';
  });
  const valueError = $derived(newValue.trim() ? '' : 'Enter a value.');

  function add(event: SubmitEvent) {
    event.preventDefault();
    tried = true;
    if (keyError || valueError) return;
    onedit(newKey.trim(), newValue.trim());
    newKey = '';
    newValue = '';
    tried = false;
  }
</script>

<section class="unknown" class:adding aria-labelledby="{uid}-title">
  <div class="intro">
    <!-- With the form, the fold around it already has this title. -->
    <h3 id="{uid}-title" class:visually-hidden={adding}>Custom settings</h3>
    <p>Keys from Rubylight's settings file that have no control here. Values are saved as text without surrounding spaces; clear one to remove its key when you save.</p>
  </div>

  {#if keys.length}
    <ul {@attach keepRowFocus}>
      {#each keys as key, index (key)}
        {@const removed = edits[key] === null}
        {@const marked = has(changes, key)}
        <li class:marked>
          <Field label="Configuration key" id="{uid}-{key}-key">
            <input id="{uid}-{key}-key" class="input mono" value={key} readonly />
          </Field>
          <Field label="Value" id="{uid}-{key}">
            <div class="value">
              <input
                id="{uid}-{key}"
                class="input mono"
                autocomplete="off"
                spellcheck="false"
                disabled={removed}
                value={text(key)}
                oninput={(event) => onedit(key, event.currentTarget.value)}
              />
              {#if removed}
                <Button size="sm" onclick={() => onundo(key)}>
                  Undo<span class="visually-hidden"> removing custom setting {index + 1}</span>
                </Button>
              {:else}
                <button type="button" class="remove" aria-label="Remove custom setting {index + 1}" title="Remove" onclick={() => onremove(key)}>
                  <Icon name="trash" size={15} />
                </button>
              {/if}
            </div>
          </Field>
          {#if removed}
            <p class="state">Removed when saved</p>
          {:else if marked}
            <p class="state">
              <span class="changed">{has(stored, key) ? 'Changed' : 'New'}</span>
              <button type="button" class="link" onclick={() => onundo(key)}>
                Undo<span class="visually-hidden"> custom setting {index + 1}</span>
              </button>
            </p>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if adding}
    <form class="add" onsubmit={add} aria-label="Add a custom setting">
      <Field label="Configuration key" id="{uid}-new-key" error={tried && keyError ? keyError : undefined}>
        <input id="{uid}-new-key" class="input mono" autocomplete="off" spellcheck="false" bind:value={newKey} />
      </Field>
      <Field label="Value" id="{uid}-new-value" error={tried && valueError ? valueError : undefined}>
        <input id="{uid}-new-value" class="input mono" autocomplete="off" spellcheck="false" bind:value={newValue} />
      </Field>
      <div class="add-action">
        <Button type="submit" size="sm" icon="plus">Add setting</Button>
      </div>
    </form>
  {/if}
</section>

<style>
  .unknown {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-5) var(--inset);
    border-top: 1px solid var(--line);
    min-width: 0;
  }
  .unknown:first-child {
    border-top: 0;
  }
  /* Under the fold's own title, which has its room already. */
  .adding {
    padding-top: var(--space-1);
  }
  .intro {
    display: grid;
    gap: 3px;
  }
  /* Matches the section headings above it. */
  h3 {
    font-size: var(--text);
    font-weight: var(--weight-semibold);
  }
  .intro p {
    font-size: var(--text-sm);
    color: var(--muted);
    line-height: 1.45;
    max-width: 68ch;
  }
  .state {
    font-size: var(--text-xs);
    color: var(--muted);
  }
  ul {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    overflow: clip;
  }
  li {
    display: grid;
    grid-template-columns: minmax(120px, 220px) minmax(0, 1fr);
    align-items: center;
    gap: var(--space-1) var(--space-3);
    padding: var(--space-2) var(--space-3);
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  li.marked {
    background: var(--sunken);
  }
  .value {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
  }
  .value .input:disabled {
    text-decoration: line-through;
  }
  .state {
    grid-column: 2;
    display: flex;
    gap: var(--space-3);
  }
  .changed {
    color: var(--ink);
    font-weight: var(--weight-semibold);
  }
  .remove {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--control-height);
    height: var(--control-height);
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: none;
    color: var(--muted);
    cursor: pointer;
  }
  .remove:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .link {
    border: 0;
    padding: 0;
    background: none;
    color: var(--ink-2);
    font-size: var(--text-xs);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .add {
    display: grid;
    grid-template-columns: minmax(120px, 220px) minmax(0, 1fr) auto;
    align-items: start;
    gap: var(--space-2) var(--space-3);
  }
  .add-action {
    /* Line up with the inputs, below the labels. */
    padding-top: calc(var(--text-sm) * var(--leading) + var(--space-1-5));
  }
  @media (max-width: 620px) {
    li,
    .add {
      grid-template-columns: minmax(0, 1fr);
    }
    .state {
      grid-column: 1;
    }
    .add-action {
      padding-top: 0;
    }
  }
</style>
