// Confirming removal of a private network before deleting its local node identity.
import { api, type PrivateNetworks } from '../../lib/api';
import { confirm } from '../../lib/feedback.svelte';

export type NetworkProfile = PrivateNetworks['profiles'][number];

export function networkLabel(profile: Pick<NetworkProfile, 'provider' | 'network'>): string {
  const provider = profile.provider === 'tailscale' ? 'Tailscale' : 'ZeroTier';
  const network = profile.network.trim();
  return network ? `${provider} ${network}` : provider;
}

/** Asks before removing a private network; cancellation sends nothing. */
export async function removeNetwork(
  profile: Pick<NetworkProfile, 'id' | 'provider' | 'network'>,
  run: (task: () => Promise<PrivateNetworks>) => Promise<void>,
): Promise<boolean> {
  const name = networkLabel(profile);
  const ok = await confirm({
    title: `Remove ${name}?`,
    message: 'Removing a network disconnects its streams and deletes this app’s local network identity.',
    confirm: 'Remove',
    danger: true,
  });
  if (!ok) return false;
  await run(() => api.health.changeNetwork({ remove: profile.id }));
  return true;
}
