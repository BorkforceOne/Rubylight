<script lang="ts" module>
  import type { IconName } from './Icon.svelte';

  export interface Place {
    href: string;
    icon: IconName;
    name: string;
    /** What is there, in one sentence. */
    about: string;
  }
</script>

<script lang="ts">
  import Icon from './Icon.svelte';
  import { link } from '../lib/router.svelte';

  // Rows that lead to other pages, each a whole-row link.
  let { places }: { places: readonly Place[] } = $props();
</script>

<ul>
  {#each places as place (place.href)}
    <li>
      <a href={place.href} use:link>
        <Icon name={place.icon} size={20} />
        <span class="words"><strong>{place.name}</strong><span>{place.about}</span></span>
        <Icon name="chevron" size={18} />
      </a>
    </li>
  {/each}
</ul>

<style>
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  a {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--space-4);
    padding: var(--space-4) var(--inset);
    color: var(--muted);
    text-decoration: none;
    transition: background var(--duration-fast);
  }
  li:first-child a {
    border-start-start-radius: var(--radius-lg);
    border-start-end-radius: var(--radius-lg);
  }
  li:last-child a {
    border-end-start-radius: var(--radius-lg);
    border-end-end-radius: var(--radius-lg);
  }
  a:hover {
    background: var(--sunken);
  }
  .words {
    display: grid;
    gap: 2px;
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
  }
  strong {
    color: var(--ink);
    font-size: var(--text);
  }
</style>
