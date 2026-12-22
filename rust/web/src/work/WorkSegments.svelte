<script lang="ts" generics="T extends string | number">
  /** One answer out of a few short ones, side by side: radio buttons drawn as one control. */
  let {
    legend,
    hideLegend = false,
    options,
    value,
    disabled = false,
    onchange,
  }: {
    legend: string;
    hideLegend?: boolean;
    options: readonly { value: T; label: string }[];
    /** The chosen value; anything else when none of them is. */
    value: T | null;
    disabled?: boolean;
    onchange: (value: T) => void;
  } = $props();

  const name = $props.id();
</script>

<fieldset {disabled}>
  <legend class:visually-hidden={hideLegend}>{legend}</legend>
  <div class="segments">
    {#each options as option (option.value)}
      <label class:on={value === option.value}>
        <input type="radio" {name} value={option.value} checked={value === option.value} onchange={() => onchange(option.value)} />
        <span>{option.label}</span>
      </label>
    {/each}
  </div>
</fieldset>

<style>
  fieldset {
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
  }
  legend {
    padding: 0;
    margin-bottom: var(--space-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
  }
  .segments {
    display: grid;
    /* Alike, unless a word of a longer language needs more room. */
    grid-auto-columns: minmax(min-content, 1fr);
    grid-auto-flow: column;
    padding: var(--space-1);
    border-radius: calc(var(--radius) + 4px);
    background: var(--control);
  }
  label {
    position: relative;
    display: grid;
    place-items: center;
    min-height: var(--control-height);
    padding: var(--space-1) var(--space-2);
    border-radius: var(--radius);
    color: var(--ink-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
    overflow-wrap: normal;
    text-align: center;
    cursor: pointer;
    transition:
      background var(--duration-fast) var(--ease-standard),
      color var(--duration-fast) var(--ease-standard);
  }
  label:hover {
    color: var(--ink);
  }
  .on {
    background: var(--ink);
    color: var(--bg);
    font-weight: var(--weight-semibold);
  }
  .on:hover {
    color: var(--bg);
  }
  fieldset:disabled label {
    color: var(--muted);
    cursor: default;
  }
  fieldset:disabled .on {
    background: var(--control-hover);
  }
  input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: inherit;
  }
  label:has(input:focus-visible) {
    outline: var(--focus-width) solid var(--focus);
    outline-offset: var(--focus-offset);
  }
  @media (forced-colors: active) {
    .on {
      outline: 2px solid Highlight;
    }
  }
</style>
