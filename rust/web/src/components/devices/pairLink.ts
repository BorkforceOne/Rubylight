// The PC's toast and tray open /devices?pair=pin and /devices?pair=qr.
// The PIN link also works before the device has sent its request.
import type { Metadata } from '../../lib/api';

/** The host puts its first LAN IP in pc_address, or a computer name when there is none.
 * pc_addresses may then list only VPNs, which the QR endpoint never uses. */
export function hasPairingAddress(metadata: Metadata | null): boolean {
  const address = metadata?.pc_address || metadata?.pc_addresses?.[0];
  if (!address) return false;
  const ipv4 = /^(\d+\.\d+\.\d+\.\d+)(?::\d+)?$/.exec(address)?.[1];
  if (ipv4) return !ipv4.startsWith('127.') && ipv4 !== '0.0.0.0';
  // IPv6 is bracketed only when the host uses a custom port.
  const ipv6 = address.replace(/^\[([\da-f:]+)\](?::\d+)?$/i, '$1');
  return /^[\da-f]*:[\da-f]*:[\da-f:]*$/i.test(ipv6) && ipv6 !== '::1' && ipv6 !== '::';
}

export type PairTarget = 'pin' | 'waiting' | 'qr' | 'allow';

export function pairLinkTarget(want: string | null, waiting: number, qr: boolean, off = false): PairTarget | null {
  if (want === 'pin') return off ? 'allow' : waiting > 0 ? 'pin' : 'waiting';
  if (want === 'qr') return !off && qr ? 'qr' : 'allow';
  return null;
}
