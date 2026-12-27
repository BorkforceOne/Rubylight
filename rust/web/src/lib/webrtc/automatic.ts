// The PC already reacts to losses and transport feedback during playback (host/webrtc/bwe.rs).
// Use the browser's measurements to start the next Auto stream on this connection. The cache
// belongs to one ConsoleStream, so reconnecting to a different PC cannot reuse a measurement.
import { readStats, type Look, type Stat, type StatsReport } from './stats';

const MIN_KBPS = 10_000; // capabilities.rs, BITRATE_RANGE_KBPS
const FRESH_MS = 5 * 60_000;

/** Some browsers expose an incoming estimate, others only the local upload estimate. Never
 * substitute upload speed, a Wi-Fi link rate or a navigator.connection.downlink estimate. */
export function incomingKbps(report: StatsReport): number | null {
  const pairs: Stat[] = [];
  const selected = new Set<string>();
  report.forEach((stat) => {
    if (stat.type === 'transport' && stat.selectedCandidatePairId) selected.add(stat.selectedCandidatePairId);
    if (stat.type === 'candidate-pair' && stat.state === 'succeeded') pairs.push(stat);
  });
  if (selected.size > 1) return null;
  const active = pairs.filter((pair) => selected.size ? selected.has(pair.id ?? '') : pair.nominated);
  const bps = active.length === 1 ? active[0]?.availableIncomingBitrate : undefined;
  return typeof bps === 'number' && Number.isFinite(bps) && bps > 0 ? bps / 1000 : null;
}

type Sample = { at: number; capacity: number | null; received: number; loss: number | null };

function connectionType(): string | undefined {
  return (globalThis.navigator as (Navigator & { connection?: { type?: string } }) | undefined)?.connection?.type;
}

export class AutoBitrate {
  private recent: Sample[] = [];
  private previous: Look | null = null;
  private measured: { at: number; kbps: number } | null = null;
  private network = connectionType();

  start(usual: number, now: number): number {
    const saved = this.measured;
    const sameNetwork = connectionType() === this.network && globalThis.navigator?.onLine !== false;
    // A lower start is also WebRTC's ceiling. Consume this measurement once, so the next
    // stream needs new evidence of its own.
    this.clear();
    if (!saved || !sameNetwork || now < saved.at || now - saved.at > FRESH_MS) return usual;
    return Math.min(usual, Math.max(MIN_KBPS, Math.floor(saved.kbps / 100) * 100));
  }

  clear() {
    this.network = connectionType();
    this.previous = this.measured = null;
    this.recent = [];
  }

  sample(report: StatsReport, now: number, started: number) {
    if (connectionType() !== this.network || (this.previous && now - this.previous.at > 2500)) this.clear();
    const { look, stats } = readStats(report, this.previous, now);
    this.previous = look;
    const moving = stats.fps !== null && stats.fps >= 10 && stats.mbps !== null && stats.mbps > 0;
    if (!moving || (stats.framesDropped ?? 0) > 0 || (stats.decodeMs ?? 0) * (stats.fps ?? 0) >= 1000) {
      this.recent = [];
      return;
    }
    this.recent.push({ at: now, capacity: incomingKbps(report), received: (stats.mbps ?? 0) * 1000, loss: stats.lossPercent });
    if (this.recent.length > 10) this.recent.shift();
    const capacities = this.recent.flatMap((s) => s.capacity === null ? [] : [s.capacity]).sort((a, b) => a - b);
    if (capacities.length >= 5) {
      // The same 1.5× headroom as Nightjar's connection test. A clean delivery is a floor.
      const clean = this.recent.every((s) => s.loss === 0) ? Math.min(...this.recent.map((s) => s.received)) : 0;
      this.measured = { at: now, kbps: Math.max(clean, capacities[Math.floor(capacities.length / 2)]! * 2 / 3) };
      return;
    }
    // Throughput alone measures the picture, not available bandwidth. Without an estimate,
    // require sustained losses on moving video as in StreamHealth before taking a single step.
    if (this.recent.length < 10) return;
    if (this.recent.every((s) => (s.loss ?? 0) < 2)) this.measured = null;
    if ((stats.lossPercent ?? 0) < 2) return;
    const affected = this.recent.filter((s) => now - s.at < 6000 && (s.loss ?? 0) >= 2);
    if (affected.length < 4) return;
    this.measured = { at: now, kbps: Math.max(started * 0.8, ...affected.map((s) => s.received)) };
  }

  watch(pc: RTCPeerConnection, started: number): () => void {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const read = async () => {
      if (globalThis.document?.hidden || globalThis.navigator?.onLine === false) {
        this.clear();
      } else {
        try {
          const report = await pc.getStats();
          if (active && !globalThis.document?.hidden) this.sample(report, performance.now(), started);
        } catch {
          // A browser that cannot report statistics still plays at the host's default.
          if (active) this.clear();
        }
      }
      if (active) timer = setTimeout(read, 1000);
    };
    timer = setTimeout(read, 1000);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }
}
