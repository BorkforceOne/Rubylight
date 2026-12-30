<script lang="ts">
  // What this host's system can't do yet, in place of the controls for it.
  import Panel from './Panel.svelte';
  let { text, title, id }: { text: string; title?: string; id?: string } = $props();
</script>

<Panel {title} {id}><p class="muted">{text}</p></Panel>
