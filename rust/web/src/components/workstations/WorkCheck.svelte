<script lang="ts">
  // One PC check: what Rubylight found and, where it knows one, the repair.
  import { settingLink } from '../../lib/quick-switch';
  import { link } from '../../lib/router.svelte';
  import {
    checkStateLabel,
    isLaterCheck,
    repairNeeds,
    type WorkstationCapabilities,
    type WorkstationCheck,
    type WorkstationRepairAction,
    type WorkstationSetupState,
  } from '../../lib/workstations';
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';

  let {
    check,
    setupState,
    capabilities,
    stale = false,
    primary = false,
    disabled = false,
    repairing = false,
    onrepair,
  }: {
    check: WorkstationCheck;
    /** How far Work is: it decides how a check without an answer reads. */
    setupState?: WorkstationSetupState;
    capabilities?: WorkstationCapabilities;
    /** The report is old: say what it found, offer nothing to press. */
    stale?: boolean;
    /** Its repair is the next thing to do on the page. */
    primary?: boolean;
    disabled?: boolean;
    repairing?: boolean;
    /** Offers the check's repair; without it the check is only a report. */
    onrepair?: (action: WorkstationRepairAction) => void;
  } = $props();

  const context = $derived({ setupState, capabilities });
  const repair = $derived(stale || !onrepair ? undefined : check.repair);
</script>

<div class="check {check.state}">
  <span class="mark" aria-hidden="true">
    {#if check.state === 'pass'}<Icon name="check" size={18} />
    {:else if check.state === 'blocked'}<Icon name="alert" size={18} />
    {:else if isLaterCheck(check, context)}<Icon name="clock" size={18} />
    {:else}<span class="ring"></span>{/if}
  </span>
  <div class="words">
    <h3>{check.title}{' '}<span class="state">{checkStateLabel(check, context)}</span></h3>
    {#if check.detail}<p>{check.detail}</p>{/if}
    {#if check.id === 'encoder' && check.state === 'blocked' && !stale}
      <a href={settingLink('encoder')} use:link>Encoder settings</a>
    {/if}
    {#if repair}
      {@const needs = repairNeeds(repair)}
      {#if needs}<p class="needs">{needs}</p>{/if}
    {/if}
  </div>
  {#if repair}
    <div class="repair">
      <Button
        size="sm"
        variant={primary ? 'primary' : 'secondary'}
        disabled={disabled || repairing}
        busy={repairing}
        onclick={() => onrepair?.(repair)}
      >
        {repair.label || 'Review repair'}
      </Button>
    </div>
  {/if}
</div>

<style>
  .check {
    display: grid;
    grid-template-columns: 18px minmax(0, 1fr) auto;
    align-items: start;
    gap: var(--space-1) var(--space-3);
    padding-block: var(--space-3);
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
  }
  .mark { display: grid; place-items: center; height: 21px; color: var(--muted); }
  .pass .mark { color: var(--ok); }
  .blocked .mark { color: var(--danger); }
  .ring { width: 10px; height: 10px; border-radius: 50%; box-shadow: var(--ring-hollow); }
  .words { display: grid; justify-items: start; gap: 2px; min-width: 0; }
  h3 { font-size: var(--text-sm); font-weight: var(--weight-semibold); line-height: var(--leading-snug); letter-spacing: normal; }
  .state { margin-inline-start: var(--space-1); color: var(--muted); font-size: var(--text-xs); font-weight: var(--weight-medium); }
  .blocked .state { color: var(--danger); }
  p { max-width: 70ch; color: var(--ink-2); overflow-wrap: anywhere; }
  .needs { color: var(--muted); font-size: var(--text-xs); }
  a { display: inline-flex; align-items: center; min-height: var(--control-height); font-weight: var(--weight-medium); }
  .repair { align-self: center; min-width: 0; }
  @container (max-width: 560px) {
    .check { grid-template-columns: 18px minmax(0, 1fr); }
    .repair { grid-column: 2; padding-top: var(--space-1); }
  }
</style>
