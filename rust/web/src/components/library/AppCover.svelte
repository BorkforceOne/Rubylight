<script lang="ts">
  /** A library app's cover: the host's copy of its art, or an unsaved choice, drawn by Cover. */
  import { api } from '../../lib/api';
  import { coverVersion } from './app';
  import Cover from './Cover.svelte';
  import type { CoverOrientation, CoverStyle } from './cover-generator';

  let {
    name,
    uuid,
    path = '',
    src: override,
    alt = '',
    style = '',
    orientation = 'portrait',
  }: {
    name: string;
    uuid?: string;
    /** The app's 'image-path'; empty means no cover. */
    path?: string;
    /** Show this image instead of the host's copy (an unsaved choice). */
    src?: string;
    alt?: string;
    style?: CoverStyle | 'auto' | '';
    orientation?: CoverOrientation;
  } = $props();

  const src = $derived(override || (uuid && path ? api.apps.coverUrl(uuid, coverVersion(path)) : ''));
</script>

<Cover {name} {uuid} {src} {alt} {style} {orientation} />
