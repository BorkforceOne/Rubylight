<script lang="ts">
  import { tick } from 'svelte';
  import Disclosure from '../components/Disclosure.svelte';
  import FailureText from '../components/FailureText.svelte';
  import AuthLayout from '../components/AuthLayout.svelte';
  import Button from '../components/Button.svelte';
  import Field from '../components/Field.svelte';
  import PasswordField from '../components/shell/PasswordField.svelte';
  import { api } from '../lib/api';
  import { navigate } from '../lib/router.svelte';
  import { checkSession } from '../lib/session.svelte';

  let username = $state('admin');
  let showUsername = $state(false);
  let password = $state('');
  let busy = $state(false);
  // Preserve first-run sign-in behaviour while letting a shared browser opt out.
  let remember = $state(true);
  let created = $state(false);
  let error = $state('');
  /** Create account was pressed: missing or short values show their message from then on. */
  let tried = $state(false);

  // The button stays a ready primary button; what is missing shows on the field when it is pressed.
  /** The host takes the first account from this PC only; an address other than localhost may be a phone's. */
  const local = typeof location === 'undefined' || ['localhost', '127.0.0.1', '[::1]'].includes(location.hostname);
  const problems = $derived({
    username: username.trim() ? '' : 'Enter a username.',
    password: [...password].length >= 8 ? '' : 'Use at least 8 characters.',
  });
  const usernameError = $derived(tried ? problems.username : '');
  const passwordError = $derived(tried ? problems.password : '');

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy || created) return;
    // Saved values can arrive without input events from a password manager.
    const form = new FormData(event.currentTarget as HTMLFormElement);
    username = String(form.get('username') ?? '');
    password = String(form.get('password') ?? '');
    error = '';
    tried = true;
    const first = problems.username ? 'new-username' : problems.password ? 'new-password' : '';
    if (first) {
      if (problems.username) {
        showUsername = true;
        await tick();
      }
      document.getElementById(first)?.focus();
      return;
    }
    busy = true;
    const trimmed = username.trim();
    const persist = remember;
    let accountSaved = false;
    try {
      // The API also serves password changes, which have a separate confirmation field.
      await api.auth.setPassword({ newUsername: trimmed, newPassword: password, confirmNewPassword: password });
      accountSaved = true;
      await api.auth.login(trimmed, password, persist);
      navigate('/', { replace: true });
      await checkSession();
    } catch (failure) {
      // Creating the account and starting the browser session are separate
      // requests. Never repeat a successful password change to retry sign-in.
      if (accountSaved) {
        created = true;
        password = '';
      }
      error = failure instanceof Error ? failure.message : String(failure);
    } finally {
      busy = false;
    }
  }

  function signIn() {
    navigate('/login', { replace: true });
    void checkSession();
  }
</script>

<AuthLayout art>
  {#if created}
    <header>
      <h1>Account created</h1>
    </header>
    <div class="notice danger" role="alert"><FailureText title="This PC could not sign you in." detail={error} /></div>
    <Button variant="primary" onclick={signIn}>Continue to sign in</Button>
  {:else}
    <header>
      <h1>Set up Rubylight</h1>
      <p>Choose a password for this PC. You can change the username too.</p>
      {#if !local}<p class="elsewhere">On another device? Open this page on the PC itself: only there can the first account be made.</p>{/if}
    </header>
    <form onsubmit={submit} novalidate>
      <Disclosure title="Username" meta={username.trim()} variant="inline" bind:open={showUsername}>
        <Field label="Username" id="new-username" error={usernameError || undefined}>
          <input id="new-username" name="username" class="input" autocomplete="username" autocapitalize="none" spellcheck="false" required readonly={busy}
            aria-invalid={usernameError ? true : undefined} aria-describedby={usernameError ? 'new-username-error' : undefined} bind:value={username} />
        </Field>
      </Disclosure>
      <PasswordField id="new-password" name="password" label="Password" hint="At least 8 characters." error={passwordError} creating {busy} bind:value={password} />
      <label class="remember" inert={busy}><input type="checkbox" bind:checked={remember} /> Keep me signed in on this browser</label>
      {#if error}<div class="notice danger" role="alert"><FailureText title="This PC could not create the account." detail={error} /></div>{/if}
      <Button type="submit" variant="primary" {busy}>Create account</Button>
    </form>
  {/if}
</AuthLayout>

<style>
  .elsewhere {
    margin-top: var(--space-2);
    color: var(--muted);
    font-size: var(--text-sm);
  }
  .input[aria-invalid='true'] {
    border-color: var(--danger);
  }
</style>
