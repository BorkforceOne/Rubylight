<script lang="ts">
  // What a device may do: Play games, Watch only or Everything, and on the device page also
  // Custom, which opens the single permissions.
  import Choices, { type Choice } from '../Choices.svelte';
  import { ACCESS_CHOICES, type Access } from './access';

  let {
    value,
    legend,
    custom = false,
    recommend = false,
    onchange,
  }: {
    value: Access | 'custom' | 'none';
    legend: string;
    /** Offer Custom as a fourth choice. */
    custom?: boolean;
    /** Mark Play games as recommended. */
    recommend?: boolean;
    onchange: (value: Access | 'custom') => void;
  } = $props();

  const ICONS = { play: 'gamepad', view: 'monitor', all: 'key' } as const;
  const choices = $derived<Choice<Access | 'custom'>[]>([
    ...ACCESS_CHOICES.map((choice) => ({
      ...choice,
      icon: ICONS[choice.id],
      tag: recommend && choice.id === 'play' ? 'Recommended' : undefined,
    })),
    ...(custom ? [{ id: 'custom' as const, label: 'Custom', hint: 'Pick each permission below: List apps, View streams, Launch apps and more.', icon: 'settings' as const }] : []),
  ]);
</script>

<Choices {legend} {choices} {value} pairs={custom} {onchange} />
