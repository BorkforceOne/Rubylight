// Estimated RAM usage and achievable replay duration for Stream DVR.
// Mirrors the host's ring buffer ceiling (`dvr_max_ram_mb * 1024 * 1024` bytes)
// and duration target (`dvr_ring_seconds`: 30, 60, 90 or 120 seconds) without
// changing how settings are stored or how the host allocates memory.
import type { ConfigValue } from '../../lib/api';
import { toNumber } from './values';

const VALID_RING_SECONDS = [30, 60, 90, 120] as const;
const DEFAULT_RING_SECONDS = 60;
const DEFAULT_RAM_MB = 512;
const MIN_RAM_MB = 128;
const MAX_RAM_MB = 2048;
const BYTES_PER_MIB = 1024 * 1024;
const BYTES_PER_SEC_PER_MBPS = 125_000;

export interface DvrEstimate {
  ringSeconds: number;
  ramMiB: number;
  /** Highest stream bitrate (Mbps) where the full configured duration fits in RAM. */
  fullDurationMaxMbps: number;
  /** Configured host bitrate limit in Mbps when `max_bitrate` > 0, else null. */
  maxBitrateMbps: number | null;
}

export function resolveRingSeconds(value: unknown): number {
  const num = toNumber(value);
  if (num !== null && (VALID_RING_SECONDS as readonly number[]).includes(num)) return num;
  return DEFAULT_RING_SECONDS;
}

export function resolveRamMiB(value: unknown): number {
  const num = toNumber(value);
  if (num === null) return DEFAULT_RAM_MB;
  return Math.min(MAX_RAM_MB, Math.max(MIN_RAM_MB, Math.round(num)));
}

/** Estimated RAM needed (MiB) for `seconds` of stream video at `mbps` Mbps. */
export function estimatedRamMiB(seconds: number, mbps: number): number {
  return Math.ceil((seconds * mbps * BYTES_PER_SEC_PER_MBPS) / BYTES_PER_MIB);
}

/** Achievable replay seconds inside `ramMiB` at `mbps` Mbps, capped to `ringSeconds`. */
export function achievableSeconds(ringSeconds: number, ramMiB: number, mbps: number): number {
  if (mbps <= 0) return ringSeconds;
  const maxSecs = Math.floor((ramMiB * BYTES_PER_MIB) / (mbps * BYTES_PER_SEC_PER_MBPS));
  return Math.min(ringSeconds, maxSecs);
}

export function computeDvrEstimate(values: Record<string, ConfigValue>): DvrEstimate {
  const ringSeconds = resolveRingSeconds(values.dvr_ring_seconds);
  const ramMiB = resolveRamMiB(values.dvr_max_ram_mb);
  const fullDurationMaxMbps = Math.floor((ramMiB * BYTES_PER_MIB * 8) / (ringSeconds * 1_000_000));
  const rawMaxBitrate = toNumber(values.max_bitrate);
  const maxBitrateMbps = rawMaxBitrate !== null && rawMaxBitrate > 0 ? rawMaxBitrate / 1000 : null;
  return { ringSeconds, ramMiB, fullDurationMaxMbps, maxBitrateMbps };
}

function formatMbps(mbps: number): string {
  return Number.isInteger(mbps) ? String(mbps) : mbps.toFixed(1).replace(/\.0$/, '');
}

/** Human-readable replay buffer RAM and achievable duration summary for Settings. */
export function dvrBufferEstimate(values: Record<string, ConfigValue>): string {
  const { ringSeconds, ramMiB, fullDurationMaxMbps, maxBitrateMbps } = computeDvrEstimate(values);
  if (maxBitrateMbps !== null) {
    const neededMiB = estimatedRamMiB(ringSeconds, maxBitrateMbps);
    const actualSecs = achievableSeconds(ringSeconds, ramMiB, maxBitrateMbps);
    const rateText = formatMbps(maxBitrateMbps);
    if (actualSecs >= ringSeconds) {
      return `At your ${rateText} Mbps bitrate limit, ${ringSeconds} s uses up to ~${neededMiB} MiB of your ${ramMiB} MiB limit (full ${ringSeconds} s fits).`;
    }
    return `At your ${rateText} Mbps bitrate limit, ${ramMiB} MiB holds about ${actualSecs} s of your ${ringSeconds} s target (full ${ringSeconds} s needs ~${neededMiB} MiB).`;
  }
  const ram50 = Math.min(ramMiB, estimatedRamMiB(ringSeconds, 50));
  const secs50 = achievableSeconds(ringSeconds, ramMiB, 50);
  const secs100 = achievableSeconds(ringSeconds, ramMiB, 100);
  const secs150 = achievableSeconds(ringSeconds, ramMiB, 150);
  if (secs100 >= ringSeconds && secs150 >= ringSeconds) {
    const ram100 = estimatedRamMiB(ringSeconds, 100);
    return `${ramMiB} MiB fits the full ${ringSeconds} s up to ~${fullDurationMaxMbps} Mbps (uses ~${ram50} MiB at 50 Mbps, ~${ram100} MiB at 100 Mbps).`;
  }
  if (secs50 < ringSeconds) {
    return `${ramMiB} MiB fits the full ${ringSeconds} s up to ~${fullDurationMaxMbps} Mbps (holds ~${secs50} s at 50 Mbps, ~${secs100} s at 100 Mbps).`;
  }
  return `${ramMiB} MiB fits the full ${ringSeconds} s up to ~${fullDurationMaxMbps} Mbps (uses ~${ram50} MiB at 50 Mbps; holds ~${secs100} s at 100 Mbps, ~${secs150} s at 150 Mbps).`;
}
