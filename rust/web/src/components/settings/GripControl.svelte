<script lang="ts">
  import { gripOptions } from '../../lib/schema/rules.gen';

  let { id, label, value, inherit, describedby, onchange }: {
    id: string;
    label: string;
    value: string;
    inherit?: string;
    describedby?: string;
    onchange: (value: string) => void;
  } = $props();

  const pressed = $derived(value && value !== 'none' ? value.split('+') : []);
  // The last selector adds a button. Choosing Nothing removes just that row.
  function edit(index: number, button: string) {
    const next = [...pressed];
    next.splice(index, 1, ...(button === 'none' ? [] : [button]));
    onchange(next.join('+') || 'none');
  }
</script>

<div class="grips">
  {#each [...pressed, pressed.length ? '' : value] as part, index}
    <select
      class="select"
      id={index === 0 ? id : undefined}
      aria-label={index ? `${label} + ${index + 1}` : label}
      aria-describedby={describedby}
      value={part}
      onchange={(event) => edit(index, event.currentTarget.value)}
    >
      {#if index === pressed.length && pressed.length}
        <option value="" disabled>+</option>
      {:else if inherit && !value}
        <option value="" disabled>{inherit}</option>
      {/if}
      {#each gripOptions as option}
        {#if option.value === part || (!pressed.includes(option.value) && (option.value !== 'none' || !pressed.length || index < pressed.length))}
          <option value={option.value}>{option.label}</option>
        {/if}
      {/each}
    </select>
  {/each}
</div>

<style>
  .grips { display: grid; gap: .35rem; min-width: 0; }
  .grips select { width: 100%; }
</style>
