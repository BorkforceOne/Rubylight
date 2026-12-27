<script lang="ts">
  import FailureText from '../components/FailureText.svelte';
  import { onMount, tick } from 'svelte';
  import Button from '../components/Button.svelte';
  import AuthLayout from '../components/AuthLayout.svelte';
  import Disclosure from '../components/Disclosure.svelte';
  import Field from '../components/Field.svelte';
  import PasswordField from '../components/shell/PasswordField.svelte';
  import { ApiError, api } from '../lib/api';
  import { macHost } from '../lib/platform';
  import { navigate, query } from '../lib/router.svelte';
  import { checkSession } from '../lib/session.svelte';

  let remember = $state(false);
  let busy = $state(false);
  let error = $state('');
  let rejected = $state(false);
  // Only the host knows whether this is a local browser. Recovery runs outside it.
  let program = $state('');

  onMount(async () => {
    try {
      program = (await api.auth.status()).creds_program ?? '';
    } catch {
      // The sign-in form works without the reset help.
    }
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    // Read the fields themselves: a browser can fill saved values in
    // without the input events a binding relies on.
    const form = new FormData(event.currentTarget as HTMLFormElement);
    busy = true;
    error = '';
    try {
      await api.auth.login(String(form.get('username') ?? '').trim(), String(form.get('password') ?? ''), remember);
      const next = query('next');
      navigate(next && next.startsWith('/') && !next.startsWith('//') ? next : '/', { replace: true });
      await checkSession();
    } catch (failure) {
      rejected = failure instanceof ApiError && failure.status === 401;
      error = failure instanceof Error ? failure.message : String(failure);
      void tick().then(() => {
        const password = document.getElementById('password') as HTMLInputElement | null;
        password?.focus();
        password?.select();
      });
    } finally {
      busy = false;
    }
  }
</script>

<AuthLayout art>
  <header>
    <h1>Sign in</h1>
    <p>Use the account you made for this PC.</p>
  </header>
  <form onsubmit={submit}>
    <Field label="Username" id="username">
      <input id="username" name="username" class="input" autocomplete="username" autocapitalize="none" spellcheck="false" required readonly={busy} />
    </Field>
    <PasswordField id="password" name="password" label="Password" {busy} />
    <label class="remember" inert={busy}><input type="checkbox" bind:checked={remember} /> Keep me signed in on this browser</label>
    {#if error}<div class="notice danger" role="alert"><FailureText title={rejected ? 'Check the username and password.' : 'This PC could not sign you in.'} detail={error} /></div>{/if}
    <Button type="submit" variant="primary" {busy}>Sign in</Button>
    <div class="forgot">
      <Disclosure variant="inline" title="Forgot password?">
        {#if program}
          {#if program.toLowerCase().endsWith('.exe')}
            <p>On this PC, open the Windows Start menu and choose <strong>Reset Rubylight password</strong>. Approve the administrator prompt, then set a new password.</p>
            <p>Using the portable version? Hold Shift while opening <strong>Start Rubylight.exe</strong>.</p>
          {:else if macHost}
            <p>On a Mac, run <code>"{program}" --help</code> as the user who runs Rubylight to see the local sign-in options.</p>
          {:else}
            <p>On Linux, run <code>rubylight --help</code> as the user who runs Rubylight to see the local sign-in options.</p>
          {/if}
          <p>A profile imported from another host keeps the sign-in it had there.</p>
        {:else}
          <p>Open this page on the PC itself. It shows there how to set a new one.</p>
        {/if}
      </Disclosure>
    </div>
  </form>
</AuthLayout>

<style>
  .forgot {
    font-size: var(--text-sm);
    color: var(--ink-2);
  }
  /* Keep the summary's keyboard focus ring clear of the instructions. */
  .forgot :global(.inline > summary) {
    margin-block-end: 0;
  }
  .forgot p + p {
    margin-top: var(--space-2);
  }
  .forgot code {
    color: var(--ink);
    overflow-wrap: anywhere;
    user-select: all;
  }
</style>
