<script lang="ts">
  import Unavailable from '../components/Unavailable.svelte';
  import { MAC_UNAVAILABLE } from '../lib/platform';
</script>

<Unavailable title="Work" text={MAC_UNAVAILABLE.work} />
