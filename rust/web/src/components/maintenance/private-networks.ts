// Confirming removal of a private network before deleting its local node identity.
import { api, type PrivateNetworks } from '../../lib/api';
import { confirm } from '../../lib/feedback.svelte';

export type NetworkProfile = PrivateNetworks['profiles'][number];

// Match traverse::overlay, counting pending and offline profiles as well.
export function networkLimit(profiles: NetworkProfile[], provider: string, network = '') {
  if (profiles.length >= 8) return 'Remove a network before adding another';
  if (provider === 'zerotier' && network && profiles.some((profile) => profile.provider === 'zerotier'
      && profile.network.toLowerCase() === compactId(network).toLowerCase())) {
    return 'Network already added';
  }
  return '';
}

export function compactId(value: string): string {
  return value.replace(/[\s-]/g, '');
}

/** Managed IDs exclude the all-zero ID and ZeroTier's reserved ff range. */
export function networkRequest(provider: string, value: string, acceptRoutes: boolean) {
  if (provider === 'tailscale') return { provider, network: value.trim(), acceptRoutes };
  const network = compactId(value);
  if (provider !== 'zerotier' || !/^(?!ff|0{16})[0-9a-f]{16}$/i.test(network)) return null;
  return { provider, network, acceptRoutes };
}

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
