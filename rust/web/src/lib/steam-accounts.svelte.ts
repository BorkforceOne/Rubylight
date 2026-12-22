/**
 * The accounts Steam remembers on the PC, for the controls that choose one. Read once, when the
 * first such control shows; the names stay in this page.
 */
import { api, type SteamAccount } from './api';
import { errorMessage } from './errors';

/** What the host stores for "leave Steam as it is" where a layer below has an account. */
export const NO_ACCOUNT = 'none';

export const steamAccounts = $state<{ list: SteamAccount[] | null; problem: string }>({ list: null, problem: '' });
let reading: Promise<void> | null = null;

export function readSteamAccounts(again = false): Promise<void> {
  if (reading && !again) return reading;
  reading = api.steam
    .accounts()
    .then((answer) => {
      steamAccounts.list = answer.accounts;
      steamAccounts.problem = answer.problem ?? '';
    })
    .catch((error: unknown) => {
      steamAccounts.list = null;
      steamAccounts.problem = `The Steam accounts could not be read: ${errorMessage(error)}`;
      reading = null;
    });
  return reading;
}

/** An account in the menu: its shown name, with the sign-in name where two share it. */
export function accountLabel(account: SteamAccount, all: readonly SteamAccount[]): string {
  const shared = all.some((other) => other.id !== account.id && other.name === account.name);
  const name = shared && account.login !== account.name ? `${account.name} (${account.login})` : account.name;
  return account.remembered ? name : `${name} · needs a new sign-in on the PC`;
}

/** A stored value in words; an id only while its name is not known. */
export function accountText(value: string, all: readonly SteamAccount[] | null): string {
  if (value === '' || value === NO_ACCOUNT) return 'Leave Steam as it is';
  const account = all?.find((known) => known.id === value);
  if (account) return accountLabel(account, all ?? []);
  return all ? 'An account this PC no longer knows' : 'Chosen account';
}
