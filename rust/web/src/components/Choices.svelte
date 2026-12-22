<script lang="ts" module>
  import type { IconName } from './Icon.svelte';

  export interface Choice<T extends string = string> {
    id: T;
    label: string;
    /** What the choice means, in a sentence. */
    hint?: string;
    icon?: IconName;
    /** A quiet word after the name, such as Default. */
    tag?: string;
    disabled?: boolean;
  }
</script>

<script lang="ts" generics="T extends string">
  import Icon from './Icon.svelte';

  // One answer out of a few, each a whole card with its name and what it means.
  let {
    legend,
    hideLegend = false,
    choices,
    value,
    disabled = false,
    pairs = false,
    onchange,
  }: {
    legend: string;
    hideLegend?: boolean;
    choices: readonly Choice<T>[];
    /** The chosen id; any other text when none of them is. */
    value: string;
    disabled?: boolean;
    /** Two columns at most: four choices read as a square, not as narrow columns. */
    pairs?: boolean;
    onchange: (value: T) => void;
  } = $props();

  const name = $props.id();
</script>

<fieldset class="choice-set" {disabled}>
  <legend class:visually-hidden={hideLegend}>{legend}</legend>
  <div class="choices" class:pairs>
    {#each choices as choice (choice.id)}
      <label class="choice" class:on={value === choice.id} class:plain={!choice.icon}>
        <input
          type="radio"
          {name}
          value={choice.id}
          checked={value === choice.id}
          disabled={disabled || choice.disabled}
          onchange={() => onchange(choice.id)}
        />
        {#if choice.icon}<span class="well" aria-hidden="true"><Icon name={choice.icon} size={20} /></span>{/if}
        <span class="text">
          <span class="label">{choice.label}{#if choice.tag}{' '}<span class="tag">{choice.tag}</span>{/if}</span>
          {#if choice.hint}<span class="hint">{choice.hint}</span>{/if}
        </span>
        <span class="tick" aria-hidden="true"><Icon name="check" size={14} /></span>
      </label>
    {/each}
  </div>
</fieldset>

<style>
  .choice-set { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: var(--space-3); font-weight: var(--weight-semibold); font-size: var(--text-sm); }
  .choices { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr)); gap: var(--space-3); }
  .pairs { grid-template-columns: repeat(auto-fit, minmax(min(100%, max(240px, 50% - var(--space-3))), 1fr)); }
  .choice {
    position: relative;
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: start;
    gap: var(--space-3);
    padding: var(--space-4);
    border-radius: var(--radius-lg);
    background: var(--sunken);
    cursor: pointer;
    transition:
      box-shadow var(--duration-fast) var(--ease-standard),
      background-color var(--duration-fast) var(--ease-standard);
  }
  .plain { grid-template-columns: minmax(0, 1fr) auto; }
  .choice:hover { background: var(--control); }
  .choice.on { background: var(--control); box-shadow: var(--ring-selected); }
  .choice:has(input:disabled) { background: var(--sunken); cursor: default; }
  .choice:has(input:disabled) .label { color: var(--ink-2); }
  /* The radio is the whole card: it takes the click and the keys, the tick shows the choice. */
  .choice input { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; opacity: 0; cursor: inherit; }
  .choice:has(input:focus-visible) { outline: var(--focus-width) solid var(--focus); outline-offset: var(--focus-offset); }
  .well { display: grid; place-items: center; width: 40px; height: 40px; border-radius: var(--radius); background: var(--control); color: var(--ink-2); }
  .on .well { background: var(--control-hover); color: var(--ink); }
  .text { display: grid; gap: var(--space-1); min-width: 0; }
  .label { font-weight: var(--weight-semibold); }
  .tag { color: var(--muted); font-size: var(--text-xs); font-weight: var(--weight-medium); margin-inline-start: var(--space-1); }
  .hint { color: var(--ink-2); font-size: var(--text-sm); line-height: var(--leading-snug); }
  .tick { display: grid; place-items: center; width: 22px; height: 22px; border: 1px solid var(--line-strong); border-radius: 50%; background: var(--field); color: transparent; }
  .on .tick { border-color: var(--accent); background: var(--accent); color: var(--accent-ink); }
  @media (forced-colors: active) {
    .choice.on { outline: 2px solid Highlight; }
  }
</style>
