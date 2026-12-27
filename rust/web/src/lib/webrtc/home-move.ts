// Home passes a press to the Stream page in memory. A link, reload, browser
// history navigation or reconnect can never ask the host to move a game.
import type { App, SessionStatus, StreamSession } from '../api';
import type { AppEntry, ContinueFrom } from './client';

export type HomeMove = {
  source: ContinueFrom;
  id: string;
  name: string;
  app?: App | null;
};

export function homeMove(stream: StreamSession | null, status: SessionStatus | null, app?: App | null): HomeMove | null {
  if (!stream || stream.console || stream.state !== 'RUNNING' || stream.guest != null || stream.role !== 'stream' ||
      !stream.uuid || !status?.appRunning || status.paused || !status.launch || !status.app ||
      (app?.uuid && app.uuid !== status.app.uuid)) return null;
  return { source: { launch: status.generation ?? status.launch, device: stream.uuid }, id: String(status.app.id), name: status.app.name, app };
}

let pending: { move: HomeMove; until: number } | null = null;

export function requestMove(move: HomeMove) {
  pending = { move, until: Date.now() + 10_000 };
}

export function takeMove(): HomeMove | null {
  const request = pending;
  pending = null;
  return request && request.until > Date.now() ? request.move : null;
}

export function movingGame(move: HomeMove, apps: AppEntry[]): AppEntry | undefined {
  return apps.find(app => app.id === move.id && app.running && app.title === move.name);
}
