<script lang="ts">
  import { settingLink } from '../lib/quick-switch';
  import { link } from '../lib/router.svelte';
</script>

To play this way, choose Co-op helper in <a href={settingLink('background_mode')} use:link>Background game mode</a> and save.
It works with the games it supports, with controllers only, and blocks games with anti-cheat. With Workstation, the game
stays closed: Rubylight can’t keep its sound and controllers separate from this PC’s own yet.
