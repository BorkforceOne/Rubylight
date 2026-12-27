// Local library and session facts. Older hosts have titles but no playtime.
import type { App, ClipSummary, SessionHistoryEntry } from '../../lib/api';
import { ago, duration } from '../../lib/format';
import type { StudioFact } from './game-studio';

function played(entry: SessionHistoryEntry): boolean {
  return entry.role === 'stream' && entry.end_reason !== 'start_failed' &&
    entry.duration_ms > 0 && entry.started_unix_ms > 0 && entry.ended_unix_ms > entry.started_unix_ms;
}

/** Sum the union of intervals so two screens showing one game count once. */
export function streamed(entries: SessionHistoryEntry[], title: string): number {
  const games = entries.filter(row => played(row) && row.app === title)
    .sort((a, b) => a.started_unix_ms - b.started_unix_ms);
  let end = 0;
  let time = 0;
  for (const game of games) {
    const start = Math.max(end, game.started_unix_ms, game.ended_unix_ms - game.duration_ms);
    time += Math.max(0, game.ended_unix_ms - start);
    end = Math.max(end, game.ended_unix_ms);
  }
  return time;
}

export function gameActivity(app: App, entries: SessionHistoryEntry[]): StudioFact[] {
  const facts: StudioFact[] = [];
  if (app['not-installed'] === true) facts.push({ text: 'Not installed', tone: 'warn' });
  const minutes = app['playtime-minutes'] ?? 0;
  if (minutes > 0) facts.push({ text: `${duration(minutes * 60)} played`, tone: 'neutral' });
  else {
    const ms = streamed(entries, app.name);
    if (ms > 0) facts.push({ text: `${duration(ms / 1000)} streamed recently`, tone: 'neutral' });
  }
  const last = entries.reduce((at, row) => played(row) && row.app === app.name
    ? Math.max(at, row.ended_unix_ms / 1000) : at, app['last-played'] ?? 0);
  if (last > 0) facts.push({ text: `Last played ${ago(last)}`, tone: 'neutral' });
  return facts;
}

/** On Home, show only captures belonging to the latest recent session.
 * The recording's file can finish just after the stream ends. */
export function recentClips(clips: ClipSummary[], entries: SessionHistoryEntry[], now: number): ClipSummary[] {
  const latest = entries.find(played);
  if (!latest || !latest.app || now - latest.ended_unix_ms > 86_400_000) return [];
  return clips.filter(clip => clip.app_title === latest.app && clip.created_unix_ms >= latest.started_unix_ms
    && clip.created_unix_ms <= latest.ended_unix_ms + 60_000);
}
