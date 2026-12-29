// The README's console pictures, browser /play & /guest captures, and animated tours,
// rendered from rust/web with every /api (and WebRTC) request answered here: no host is contacted.
//
// cd rust/web && npm ci && cd ../..
// node docs/media/capture_readme.cjs <outdir> [stills|browser|decky|tour|mcp-demo|mcp|all]
//
// CONSOLE_DIST=rust/web/dist takes the console `npm run build` wrote instead of compiling it page by page.
//
// Needs Playwright and Chromium, as capture_console.cjs does (PLAYWRIGHT_MODULE,
// CHROMIUM_EXECUTABLE), and takes the made-up host, devices, games and covers from it.
// Writes <outdir>/stills/<page>-<theme>.png, light and dark at twice the pixels, with the
// guides' pictures as stills/guide-*-dark.png, <outdir>/browser/browser-{play,guest}.png,
// <outdir>/decky/panel.png (after `npm run preview` in rust/decky),
// <outdir>/tour/frame-*.jpg + frames.txt and <outdir>/mcp-demo/frame-*.jpg + frames.txt.
// build_readme_media.py turns them into the files the README, the guides and the website show.
//
// Take only some again with README_STILLS=home,games, README_THEMES=dark or
// README_BROWSER=guest. README_ROUTES=1 lists the requests no fixture answers, and
// README_TIMEOUT=8000 fails sooner while an entry in `stills` is being changed.
// README_NOW=2026-12-29T13:28 sets the clock, so a picture taken later agrees with the others.
//
// The script finds things by the words on the page. When a page changes, change the
// entry in `stills`: its state, what to press first, and what the picture ends with.
//
// No picture shows an address, a MAC, a PIN or a pairing code, and the build version
// is left out so the pictures stay current across releases.
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const film = require('./capture_console.cjs');
const fakeStream = require('../../rust/web/scripts/fake-stream.cjs');

const out = path.resolve(process.argv[2] || 'readme-media');
const what = process.argv[3] || 'all';
/** README_NOW: the moment the pictures show, in local time. Without it, they show the present. */
const MOMENT = process.env.README_NOW ? new Date(process.env.README_NOW).getTime() : undefined;
const now = Math.floor((MOMENT ?? Date.now()) / 1000);
/** README_TIMEOUT: how long a control may take to appear, in milliseconds. */
const TIMEOUT = process.env.README_TIMEOUT ? Number(process.env.README_TIMEOUT) : undefined;

// The library with the launcher each game came from, so Games shows its store filters. Redline is the race the
// website, the couch menu and the players show, so it takes Redline Avenue's place here. The last ones carry
// Nightjar's demo covers (client/app/src/debug/assets/demo/art) and fill the grid's third row.
const demoArt = path.join(film.repo, 'client', 'app', 'src', 'debug', 'assets', 'demo', 'art');
const demoGames = [['night-courier', 'Night Courier', 24], ['skybound', 'Skybound', 10], ['lantern-row', 'Lantern Row', 22], ['jade-circuit', 'Jade Circuit', 20]];
const sources = ['steam', 'epic', 'steam', 'gog', 'ubisoft', 'steam', 'battlenet', 'ea', 'steam', 'microsoft', 'gog', 'steam', 'epic', 'battlenet', 'steam', 'gog', 'epic', 'steam'];
const library = [
  ...film.library.map((game) => (game.uuid === 'redline-avenue' ? { ...game, uuid: 'redline', name: 'Redline', 'image-path': 'covers/redline.webp' } : game)),
  ...demoGames.map(([uuid, name]) => ({ uuid, name, cmd: '', 'working-dir': '', 'prep-cmd': [], 'image-path': `covers/${uuid}.jpg` })),
].map((game, i) => ({
  ...game,
  'launcher-source': sources[i],
  'launcher-id': game.uuid,
  'synced-by': 'launcher',
  'last-played': now - (i + 1) * 43_200,
  ...(i === 0 ? { 'config-overrides': { max_bitrate: 60000, frame_limiter_fps_limit: 120 } } : {}),
}));
/** A game's cover on this PC, or null for a game without one. */
function coverFile(uuid) {
  const id = uuid.replace(/-coop$/, '');
  const demo = demoGames.find(([game]) => game === id);
  const file = demo ? path.join(demoArt, `${demo[2]}.jpg`) : path.join(film.covers, `${id}.webp`);
  return fs.existsSync(file) ? file : null;
}

// Streams that ended, newest first.
const ended = (ago, ran, device, name, app, extra) => ({
  id: `stream-${ago}`, device, device_name: name, app_id: 1, app, role: 'stream', transport: 'moonlight', codec: 'hevc',
  width: 1920, height: 1080, fps: 120, hdr: false, bitrate_kbps: 50_000, requested_bitrate_kbps: 50_000, mean_bitrate_kbps: 48_400,
  mean_fps: 119.6, p95_fps: 118.2, loss_percent: 0.02, end_reason: 'ended', end_detail: '', end_category: null,
  started_unix_ms: (now - ago - ran) * 1000, ended_unix_ms: (now - ago) * 1000, duration_ms: ran * 1000, ...extra,
});
const sessionHistory = [
  ended(900, 5_400, 'deck', 'Handheld', 'Ashen Crown', { width: 1280, height: 800, fps: 90, mean_fps: 89.8, p95_fps: 88.9,
    bitrate_kbps: 30_000, requested_bitrate_kbps: 30_000, mean_bitrate_kbps: 28_900 }),
  ended(22_000, 7_800, 'tv', 'Living room TV', 'Starfall Vanguard', { codec: 'av1', width: 3840, height: 2160, fps: 120, hdr: true,
    mean_fps: 119.9, p95_fps: 119.1, bitrate_kbps: 80_000, requested_bitrate_kbps: 80_000, mean_bitrate_kbps: 77_300, loss_percent: 0 }),
  ended(95_000, 2_700, 'laptop', 'Laptop', 'Redline', { codec: 'pyrowave', width: 2560, height: 1440, fps: 120,
    bitrate_kbps: 400_000, requested_bitrate_kbps: 400_000, mean_bitrate_kbps: 391_000, loss_percent: 0 }),
  ended(180_000, 4_100, 'deck', 'Handheld', 'Pip & Bloom', { width: 1280, height: 800, fps: 90, mean_fps: 89.7, p95_fps: 88.4,
    bitrate_kbps: 30_000, requested_bitrate_kbps: 30_000, mean_bitrate_kbps: 27_800, loss_percent: 0.11 }),
  ended(270_000, 9_300, 'tv', 'Living room TV', 'Tidebound', { codec: 'av1', width: 3840, height: 2160, fps: 60, hdr: true,
    mean_fps: 59.8, p95_fps: 58.9, bitrate_kbps: 80_000, requested_bitrate_kbps: 80_000, mean_bitrate_kbps: 76_100, loss_percent: 0.03 }),
  ended(360_000, 3_300, 'laptop', 'Laptop', 'Chrome Syndicate', { width: 2560, height: 1440, fps: 120, hdr: true,
    bitrate_kbps: 60_000, requested_bitrate_kbps: 60_000, mean_bitrate_kbps: 57_200, loss_percent: 0.05 }),
];

// A running stream, with live pipeline rates and telemetry history.
const running = (uuid, name, size) => ({
  ...film.streamOf(uuid, name, { ...size, capture_backend: 'idd-push', chroma: '420', bit_depth: 10, rtt_ms: 2.5, jitter_ms: 0.37 }),
  pipeline_rates: {
    source_mhz: 120_000,
    capture_mhz: 119_900,
    submit_mhz: 119_900,
    output_mhz: 119_900,
    repeat_mhz: 0,
    window_ms: 5_000,
  },
  stutter: { windows: 507, pictures: 304_200, late_pictures: 0, lost_ms: 0, dominant: null,
    stages: [], not_measured: ['game', 'network', 'decode', 'present'] },
});
// The phone that Nightjar's own pictures show with the same game and PC.
const stream = running('phone', 'Phone', { width: 2400, height: 1080 });
// With the console on a phone, the game plays on the TV.
const tvStream = running('tv', 'Living room TV', { width: 3840, height: 2160 });

// Stream DVR: the replay buffer of the running stream and the clips saved from earlier ones, newest first.
const GB = 1024 ** 3;
const clip = (ago, app_title, seconds, kind, extra = {}) => ({
  id: `clip-${String(ago).padStart(8, '0')}`, app_title, created_unix_ms: (now - ago) * 1000, duration_ms: seconds * 1000,
  width: 2560, height: 1440, fps: 120, codec: 'hevc', hdr: true, container: 'mp4', size_bytes: Math.round(seconds * 7_300_000),
  kind, recovered: false, ...extra,
});
const clips = [
  clip(420, 'Redline', 60, 'replay', { codec: 'av1' }),
  clip(2_700, 'Ashen Crown', 30, 'replay'),
  clip(23_400, 'Starfall Vanguard', 312, 'manual', { width: 3840, height: 2160, fps: 60, codec: 'av1', size_bytes: 1_610_000_000 }),
  clip(97_000, 'Chrome Syndicate', 90, 'replay', { hdr: true, codec: 'hevc' }),
  clip(183_000, 'Pip & Bloom', 45, 'replay', { width: 1280, height: 800, fps: 90, hdr: false }),
];
const clipBytes = clips.reduce((sum, c) => sum + c.size_bytes, 0);
const dvr = (streaming) => ({
  enabled: true, state: streaming ? 'armed' : 'off', reason: streaming ? 'none' : 'not_streaming',
  ring_buffered_secs: streaming ? 120 : 0, ring_capacity_secs: 120, recording: false, recording_elapsed_secs: 0,
  quota_used_bytes: clipBytes, quota_limit_bytes: 20 * GB, clips_dir_available: true, container: 'mp4',
  clips_dir: 'D:\\Clips',
});

// Displays as Windows arranges them: desk monitor, portrait side monitor, and virtual stream display.
const displays = [
  { device_id: 'desk', display_name: 'DISPLAY1', friendly_name: 'Desk monitor', hdr_supported: true, hdr_enabled: true, primary: true,
    x: 0, y: 0, width: 2560, height: 1440, refresh: 165, scale: 100, virtual: false, notes: [] },
  { device_id: 'side', display_name: 'DISPLAY2', friendly_name: 'Side monitor', hdr_supported: false, hdr_enabled: false, primary: false,
    x: -1080, y: -240, width: 1080, height: 1920, refresh: 60, scale: 100, virtual: false, notes: [] },
  { device_id: 'virtual', display_name: 'DISPLAY3', friendly_name: 'Rubylight virtual display', hdr_supported: true, hdr_enabled: true,
    primary: false, x: 2560, y: 0, width: 2560, height: 1600, refresh: 120, scale: 150, virtual: true, notes: [] },
];

// Sample MCP agent lease for the README's still and film. Its actions are worded as the host's guard and bridge log them
// (mcp_ipc/guard.rs, mcp_bridge.rs): how much was typed and never what, and a picture only as a frame.
const mcpAgentActions = [
  { timestamp_ms: (now - 18) * 1000, tool: 'agent_control', summary: 'session approved', outcome: 'allowed' },
  { timestamp_ms: (now - 14) * 1000, tool: 'screen_capture', summary: 'frame', outcome: 'allowed' },
  { timestamp_ms: (now - 9) * 1000, tool: 'mouse_action', summary: 'Click', outcome: 'allowed' },
  { timestamp_ms: (now - 5) * 1000, tool: 'keyboard_type', summary: '7 chars', outcome: 'allowed' },
  { timestamp_ms: (now - 2) * 1000, tool: 'screen_capture', summary: 'frame', outcome: 'allowed' },
];
const mcpTakenOver = { tool: 'panic_kill_switch', summary: 'panic hotkey triggered; all inputs released', outcome: 'preempted' };
const mcpAgentReady = {
  active: false, paused: false, awaiting_approval: false, killed: false,
  hotkey: 'Ctrl+Alt+Esc', takeover_hotkey_registered: true, cooldown_remaining_ms: 0, recent_actions: [],
};
const mcpAgentApproval = {
  active: false, paused: false, awaiting_approval: true, killed: false, pending_request_id: 'demo-request',
  hotkey: 'Ctrl+Alt+Esc', takeover_hotkey_registered: true, cooldown_remaining_ms: 0, recent_actions: [],
};
const mcpAgentActive = {
  active: true, paused: false, awaiting_approval: false, killed: false,
  hotkey: 'Ctrl+Alt+Esc', takeover_hotkey_registered: true, cooldown_remaining_ms: 0, recent_actions: mcpAgentActions,
};
const mcpSettingsConfig = {
  mcp_computer_use_enabled: true,
  mcp_require_session_approval: true,
  mcp_panic_hotkey: 'Ctrl+Alt+Esc',
  mcp_human_takeover_cooldown_ms: 5000,
  mcp_max_actions_per_sec: 10,
  mcp_spectator_virtual_display: true,
};

// Work access is independent of permission to play. All IDs, readings and sessions are fixtures.
function workstations(active, agent = null) {
  const none = {
    view: false, control: false, wan: false, terminal: false, clipboard_read: false, clipboard_write: false,
    files_read: false, files_write: false, playback: false, microphone: false, webcam: false, printer: false,
    usb: false, tablet: false, notifications: false, require_approval: false, security_key: false,
  };
  const grant = { ...none, view: true, control: true, terminal: true, clipboard_read: true, clipboard_write: true,
    files_read: true, files_write: true, playback: true, notifications: true };
  return {
    enabled: true, background_mode: 'workstation',
    setup_state: 'ready',
    setup_message: 'Work is ready.',
    provisioning_revision: 3,
    capabilities: {
      security_key: false, wheel_input: true, pen_input: false, clipboard_image: true,
      files_download: true, multi_app: true, microphone: true, desktop_presentation: true,
    },
    provisioning: {
      enabled: true, port: 55421, playback: true, microphone: false, presentation_default: 'apps',
      applications: [
        { id: 1, name: 'Code Studio', path: 'C:\\Program Files\\Code Studio\\CodeStudio.exe' },
        { id: 2, name: 'Vector Pro', path: 'C:\\Program Files\\Vector Pro\\VectorPro.exe' },
        { id: 3, name: 'Notes', path: 'C:\\Program Files\\Notes\\Notes.exe' },
      ],
      shared_folders: [
        { id: 1, name: 'Project Files', path: 'D:\\Projects', read_only: false },
        { id: 2, name: 'Reference Assets', path: 'D:\\Assets', read_only: true },
      ],
    },
    checks: [
      { id: 'os', state: 'pass', title: 'Windows edition', detail: 'Windows 11 Pro verified.' },
      { id: 'child_sessions', state: 'pass', title: 'Child sessions', detail: 'Isolated child session ready.' },
      { id: 'audio', state: 'pass', title: 'Audio isolation', detail: 'Separate virtual speakers verified.' },
      { id: 'input', state: 'pass', title: 'Input & clipboard', detail: 'Pinned input and private clipboard verified.' },
    ],
    access: { revision: 1, profile: 'balanced', activity: [], devices: [
      { id: 'a'.repeat(64), name: 'Laptop', enabled: true, grant: { ...grant, require_approval: true } },
      { id: 'b'.repeat(64), name: 'Studio tablet', enabled: true, grant: { ...none, view: true, require_approval: true } },
      { id: 'c'.repeat(64), name: 'Handheld', enabled: true, grant: none },
    ] },
    ...(agent ? { agent } : {}),
    session: active ? {
      generation: 1, phase: 'active', started_at_ms: (now - 820) * 1000,
      presentation: 'apps', presentation_label: 'Editor and Terminal',
      controller: { id: 'laptop', name: 'Laptop', role: 'controller', path: 'lan', connected_at_ms: (now - 800) * 1000 },
      viewers: [{ id: 'tablet', name: 'Studio tablet', role: 'viewer', path: 'lan', presentation: 'single_app',
        presentation_label: 'Editor', connected_at_ms: (now - 315) * 1000 }],
      affected_apps: ['Editor', 'Terminal'],
      telemetry: { cpu: { value: 12, unit: '%', scope: 'Work session' },
        gpu: { value: 8, unit: '%', scope: 'Work encoder' },
        ram: { value: 2048, unit: 'MiB', scope: 'Work apps' },
        bandwidth: { value: 18, unit: 'Mbps', scope: 'Work stream' } },
      ...(agent ? { agent } : {}),
    } : null,
  };
}

// Private networks: one Tailscale and two ZeroTier memberships. The names, IDs and addresses are made up; the
// addresses come from the documentation ranges, so they lead nowhere.
const privateNetworks = {
  enabled: true, tailscale: true, zerotier: true, profiles: [
    { id: 'tail', provider: 'tailscale', network: 'Home tailnet', state: 'online', detail: 'studio-pc.example.net', acceptRoutes: false },
    { id: 'zt-1', provider: 'zerotier', network: 'a1b2c3d4e5f60001', state: 'online', detail: '192.0.2.24', acceptRoutes: false },
    { id: 'zt-2', provider: 'zerotier', network: 'a1b2c3d4e5f60002', state: 'online', detail: '198.51.100.24', acceptRoutes: true },
  ],
};
const internetPlay = {
  enabled: true, portMapping: true, externalIp: '203.0.113.24',
  mapping: { enabled: true, method: 'UPnP', externalIpv4: '203.0.113.24', failed: [], error: null, ipv6Method: null, ipv6Pinholes: 0, ipv6Error: null,
    mapped: [{ protocol: 'UDP', port: 47998 }, { protocol: 'TCP', port: 47984 }] },
  rendezvous: { public: [], nat: 'cone', stunError: null, dhtError: null, devices: 4, published: 4, paths: [], pathErrors: [] },
  notes: [],
};
// Invites for friends: one link not used yet and one friend's device paired from a link.
const invites = {
  links: [{ id: 1, permission: 'controller', created: now - 3600, expires: now + 23 * 3600 }],
  friends: [{ uuid: 'friend-1', name: 'Sam’s phone', permission: 'controller', until: now + 3 * 86_400 }],
  max_links: 8, default_seconds: 86_400,
};

function privacyCurtainFor(scene, streaming) {
  if (scene.curtain) return scene.curtain;
  if (!streaming) {
    return { status: true, mode: 'off', active: false, emergency_dismissed: false, can_toggle: false, monitors_covered: 0 };
  }
  const mode = scene.curtainMode ?? 'blank';
  return {
    status: true,
    mode,
    active: mode !== 'off',
    emergency_dismissed: false,
    can_toggle: true,
    monitors_covered: mode !== 'off' ? 1 : 0,
  };
}

/** `film.answer` plus the replies the README's pages read. `state` is read on every request, so a tour can change it. */
function answer(state) {
  return (url) => {
    const scene = state.scene;
    const streaming = !!(scene.streams && scene.streams.length);
    if (url.pathname === '/api/workstations') return workstations(scene.activeWork, scene.agent ?? null);
    if (url.pathname === '/api/privacy-curtain') return privacyCurtainFor(scene, streaming);
    if (url.pathname === '/api/private-networks') return privateNetworks;
    if (url.pathname === '/api/internet-play') return internetPlay;
    if (url.pathname === '/api/session-guests/invites') return invites;
    if (url.pathname === '/api/advice') return { status: true, tip: null, applied: null };
    // The launch and the game's id are what "Continue here" needs to move the stream to this browser.
    if (url.pathname === '/api/session/status' && scene.app) {
      const entry = (scene.apps ?? []).find((game) => game.name === scene.app);
      return { status: true, launch: '00000000-0000-4000-8000-000000000001', activeSessions: scene.streams?.length ?? 0, appRunning: true,
        appName: scene.app, paused: false, running: true, app: { name: scene.app, id: 1, uuid: entry?.uuid } };
    }
    if (url.pathname === '/api/display/golden_status') {
      return { status: true, exists: true, comparison_available: true, current_mismatch_reason: '' };
    }
    if (url.pathname === '/api/dvr') return dvr(streaming);
    if (url.pathname === '/api/dvr/clips') {
      return { clips, next_cursor: null, quota_used_bytes: clipBytes, quota_limit_bytes: 20 * GB };
    }
    if (url.pathname === '/api/session/suspend') {
      return streaming
        ? { status: true, state: 'ready', reason: 'none', message: null, app_title: scene.app, suspended_count: 0 }
        : { status: true, state: 'unavailable', reason: 'no_game', message: null, app_title: null, suspended_count: 0 };
    }
    // Away wake relay on, with one always-on computer that checked in a few minutes ago.
    if (url.pathname === '/api/wake-relay') {
      return { enabled: true, epoch: 1, relays: [{ id: 'a'.repeat(64), name: 'Mini PC', enrolled_unix: now - 9 * 86_400, last_seen_unix: now - 160 }] };
    }
    if (url.pathname === '/api/library/discovery') {
      return { ...film.discovery, games: film.discovery.games.map((game) => (game.uuid === 'redline-avenue' ? { ...game, uuid: 'redline', name: 'Redline' } : game)) };
    }
    if (url.pathname === '/api/display-devices') return displays;
    if (url.pathname === '/api/sessions/history') return { status: true, limit: 200, days: 90, bytes: 262_144, sessions: sessionHistory };
    if (url.pathname === '/api/logs/analysis') {
      return { status: true, findings: [], since: new Date((now - 5_400) * 1000).toISOString(), until: new Date(now * 1000).toISOString(), read_bytes: 812_544 };
    }
    if (url.pathname === '/api/config') return { sunshine_name: 'Studio PC', webrtc_server: 'enabled', ...(scene.config || {}) };
    if (url.pathname === '/api/clients/list') {
      return { status: true, clients: [
        // Co-op offers the tablet the free slot, not two devices at once.
        ...(scene.coop ? [] : [{ uuid: 'phone', name: 'Phone', enabled: true, perm: film.clients[0].perm }]),
        { ...film.clients[0], name: 'Handheld' }, film.clients[1], film.clients[2],
        { uuid: 'tablet', name: 'Studio tablet', enabled: true, perm: film.clients[1].perm, coop_join: false },
      ].map((client) => ({ ...client, connected: (scene.streams ?? []).some((item) => item.uuid === client.uuid) })) };
    }
    if (url.pathname === '/api/metadata') {
      const workActive = Boolean(scene.activeWork);
      return {
        ...film.metadata,
        host_name: 'Studio PC',
        paired_devices: 5,
        workstation: {
          enabled: true,
          readiness: 'ready',
          phase: workActive ? 'active' : 'idle',
          ...(workActive ? { controller: 'Laptop', viewers: ['Studio tablet'], viewer_count: 1 } : {}),
          ...(scene.agent ? { agent: scene.agent } : {}),
        },
        // From the documentation range: pairing offers its QR code only to a PC with an address, and HIDE_VERSION hides it.
        pc_address: '192.0.2.20',
        pc_addresses: ['192.0.2.20'],
        audio_sinks: [{ id: 'speakers', name: 'Speakers', description: '', adapter: '', default: true, virtual_sink: false }],
        webrtc: { enabled: true, running: true },
      };
    }
    const reply = film.answer(scene)(url);
    // README_ROUTES=1 lists the routes no fixture answers, so a new console page shows what it still needs.
    if (process.env.README_ROUTES && reply.available === false && Object.keys(reply).length === 3) console.log(`  fallback ${url.pathname}`);
    return reply;
  };
}

const coopEntry = { ...library.find((game) => game.name === film.coopGame), uuid: 'turbo-critters-coop', name: `${film.coopGame} (Co-op)` };
const coopStreams = film.coopStreams.map((item) => (item.uuid === 'deck' ? { ...item, device_name: 'Handheld' } : item));
const idle = { apps: library };
// A TV waits for its PIN.
const pairing = { ...idle, pending: [{ uniqueid: 'bedroom', name: 'Bedroom TV', age_seconds: 6 }] };
const streaming = { apps: library, streams: [stream], app: 'Redline', activeWork: true, curtainMode: 'blank' };
const streamingDetails = { apps: library, streams: [stream], app: 'Redline', curtainMode: 'blank' };
// Co-op with two devices in, one of them away, and one paired device that may not join yet.
const coopSession = film.coop.sessions[0];
const coopAway = { ...film.coop, sessions: [{ ...coopSession, players: [
  { slot: 0, device: 'tv', name: 'Living room TV', away: false },
  { slot: 1, device: 'deck', name: 'Handheld', away: true, rejoin_in: 84 },
  { slot: 2, device: null, name: null, away: false },
  { slot: 3, device: null, name: null, away: false },
] }] };
const sourceRate = { ...stream, pipeline_rates: { source_mhz: 48_200, capture_mhz: 48_200, submit_mhz: 48_200, output_mhz: 48_200, repeat_mhz: 0, window_ms: 5_000 }, warnings: [{ code: 'source_rate', message: 'The game is rendering about 48 fps, below the 120 fps this stream can show, so the picture cannot run smoother than that. '
  + "Raise the game's own frame-rate cap, lower its resolution or graphics settings, or lower the stream's frame rate to match." }],
  performance: { ...stream.performance, fps: 48.2, bitrate_mbps: 31.4,
    history: stream.performance.history.map((sample) => ({ ...sample, fps: sample.fps * 0.4, bitrate_mbps: sample.bitrate_mbps * 0.54 })) } };

// How people find things: the words on the page, not its classes.
const press = (page, name) => page.getByRole('button', { name }).first().click();
/** A part of a page by its heading: the smallest section that holds it. */
const part = (page, name) => page.locator('section').filter({ has: page.getByRole('heading', { name, exact: true }) }).last();
/** Nothing in a picture has the keyboard's ring: the pages move the focus for the person they lead. */
const streamCard = (page) => page.getByRole('article', { name: 'Stream to Phone' });
const unfocus = (page) => page.evaluate(() => document.activeElement?.blur());
/** Opens a fold by the name on it. */
const unfold = (page, name) => page.locator('summary').filter({ hasText: name }).first().click();

/**
 * Each still: the console page, the mocked state and what to do before the picture (`act`).
 *
 * `to` is the last thing the picture shows whole and `from` the first, when it does not start at the page's top.
 * The window takes the size that ends right after `to`: 16:10, or `window` pixels wide and as tall as that takes.
 * `crop` leaves out the rail and the empty page around `from` and `to`, so the words stay readable in a README. It
 * ends between two rows (`above`, `below`), never through one.
 * `phone` is the console on a phone. `element` pictures only that part of the page, for the guides: from its top
 * left, in the shape `guide` gives.
 */
const heading = (page) => page.getByRole('heading', { level: 1 });
const row = (key) => (page) => page.locator(`[data-setting="${key}"]`);
const details = (page) => page.getByRole('region', { name: 'Stream details' });
const live = streamingDetails;
const onTv = { ...live, streams: [tvStream] };
/** The PC's name on Home, whose own heading only screen readers get. */
const pcName = (page) => page.getByRole('main').getByText('Studio PC', { exact: true });
/** The word DEMO beside a name, where a picture shows readings. */
const demo = (locator) => locator.evaluate((node) => {
  const badge = document.createElement('span');
  badge.textContent = 'DEMO';
  badge.style.cssText = 'display:inline-block;margin-left:10px;padding:0 8px;border-radius:99px;font-size:11px;line-height:20px;'
    + 'letter-spacing:.06em;vertical-align:2px;color:var(--ink-2);border:1px solid var(--line-strong)';
  node.append(badge);
});
const PHONE = { width: 390, height: 844 };
const NARROW = 620;
const stills = {
  // Home while a device streams: the game, its health, the curtain and the work session beside it.
  stream: { path: '/', scene: streaming, scale: 2.5, act: (page) => demo(pcName(page)),
    to: (page) => page.getByRole('navigation', { name: 'Work', exact: true }) },
  // The same for the first picture of all, narrow enough to stay readable there.
  stage: { path: '/', scene: { ...streaming, curtainMode: 'off' }, window: 800, crop: true, scale: 3, from: heading, to: (page) => page.getByRole('group', { name: 'Privacy curtain' }) },
  // Where a frame's time goes on the PC: the charts, the bar with its stages and the figures below.
  details: { path: '/', scene: live, window: 1216, crop: true, above: 14, below: 14, from: details, to: details,
    act: async (page) => { await press(page, 'Stream details'); await demo(details(page).getByRole('heading').first()); } },
  // Two whole rows, with the game that runs marked and the live badge in the rail. It ends in the gap above the third.
  games: { path: '/library', scene: live, window: 1216, to: (page) => page.getByRole('link', { name: /Iron Meridian/ }), after: 12 },
  // Pictures that stand side by side, half as wide: the console as a narrow window shows it.
  game: { path: '/library/ashen-crown', scene: idle, window: NARROW, crop: true,
    act: async (page) => {
      await press(page, 'Stream settings');
      if (!(await page.getByLabel('Stream preset').first().isVisible())) await unfold(page, 'Custom for this game');
    },
    from: (page) => page.locator('.art-stage').first(), to: (page) => page.getByRole('article', { name: 'Maximum bitrate' }), below: 0 },
  // Settings that wait for another one say which, and a value of your own can still be reset.
  search: { path: '/settings', scene: { ...idle, config: { dvr_quota_gb: 60 } }, window: NARROW, crop: true,
    act: async (page) => { await page.getByRole('searchbox', { name: 'Search settings' }).fill('clips'); await unfocus(page); },
    from: heading, to: row('dvr_quota_gb'), below: 0 },
  // The virtual display and what the monitors do meanwhile, with its drawing.
  settings: { path: '/settings', scene: idle, window: NARROW, crop: true, from: (page) => page.getByRole('heading', { name: 'Picture', exact: true }),
    to: row('virtual_display_layout'), below: 0 },
  // The displays as Windows arranges them, without the maintenance rows below.
  displays: { path: '/troubleshoot', scene: idle, window: NARROW, crop: true, from: (page) => page.locator('#displays .stage'), to: (page) => page.getByRole('list', { name: 'Displays' }), below: 8 },
  active: { path: '/workstations', scene: { ...idle, activeWork: true }, window: NARROW + 40, crop: true,
    act: async (page) => { await unfold(page, 'Work telemetry'); await demo(heading(page)); }, from: heading, to: (page) => part(page, 'Active Work session') },
  access: { path: '/workstations', scene: idle, window: NARROW + 40, crop: true, from: (page) => page.locator('#device-access'),
    act: (page) => press(page, 'Edit access for Laptop'), to: (page) => page.getByText('Ask for confirmation on this PC'), below: 14 },
  // The whole panel, from its title to the button that adds one more network.
  networks: { path: '/settings/network', scene: { ...idle, config: { internet_play: true } }, window: 1500, crop: true, above: 20, below: 20,
    from: (page) => part(page, 'Private networks'), to: (page) => part(page, 'Private networks') },
  devices: { path: '/devices?pair=qr', scene: idle, window: 1216, crop: true, act: (page) => unfocus(page),
    from: heading, to: (page) => part(page, 'Pair a device') },
  sessions: { path: '/sessions', scene: idle, window: 1376, crop: true, act: (page) => demo(heading(page)), from: heading, to: (page) => part(page, 'History') },
  clips: { path: '/clips', scene: live, window: 1400, crop: true, from: heading, to: (page) => part(page, 'Saved clips') },
  'mcp-active': { path: '/workstations', scene: { ...idle, activeWork: true, agent: mcpAgentActive }, window: 1216, crop: true,
    act: async (page) => { await unfold(page, 'Recent agent actions'); await demo(heading(page)); }, from: heading, to: (page) => part(page, 'Active Work session') },
  'phone-home': { path: '/', scene: onTv, phone: true, act: (page) => demo(pcName(page)) },
  'phone-games': { path: '/library', scene: onTv, phone: true },
  'phone-clips': { path: '/clips', scene: onTv, phone: true },
  // The guides' pictures (docs/media/showcase): one part of a page, in the dark theme.
  'guide-devices': { path: '/devices?pair=qr', scene: pairing, guide: [1190, 612], window: 1500, element: (page) => part(page, 'Pair a device'),
    act: (page) => unfocus(page) },
  'guide-coop-ready': { path: '/library/turbo-critters', scene: idle, guide: true, window: 1216, crop: true, act: (page) => press(page, 'Edit game'),
    from: (page) => part(page, 'Play together'), to: (page) => part(page, 'Play together') },
  'guide-coop-home': { path: '/', scene: { apps: [...library, coopEntry], streams: coopStreams.slice(0, 1), app: coopEntry.name, coop: coopAway },
    guide: [1440, 619], window: 1475, element: (page) => part(page, film.coopGame) },
  // The card a stream has when more than one device plays, without the lines that part it from the cards around it.
  'guide-source-rate': { path: '/', scene: { ...streamingDetails, streams: [coopStreams[0], sourceRate] }, guide: true, window: 1216, crop: true, pad: 18, above: 14, below: 2,
    act: (page) => demo(streamCard(page).getByRole('heading').first()),
    from: (page) => streamCard(page).getByRole('button', { name: 'Leave' }), to: (page) => streamCard(page).locator('details').first() },
};
const README_STILLS = Object.keys(stills);

async function open(browser, base, { width, height, scale, theme }, state) {
  // English dates and numbers, whatever the capturing PC's language.
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, colorScheme: theme, locale: 'en-US' });
  if (MOMENT) await context.clock.install({ time: MOMENT });
  await context.addInitScript((value) => {
    try { localStorage.setItem('butterpollo.theme', value); } catch { /* the console falls back to system */ }
  }, theme);
  const page = await context.newPage();
  // Vite compiles a page's modules on first use, which can take a while under parallel build load.
  page.setDefaultTimeout(TIMEOUT ?? 90_000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(process.env.TOUR_DEBUG ? error.stack : error.message));
  const reply = answer(state);
  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== base) {
      errors.push(`blocked a request outside the console: ${url.origin}`);
      return route.abort();
    }
    if (!url.pathname.startsWith('/api/')) return route.continue();
    if (route.request().method() !== 'GET') {
      // Devices asks for a pairing code as it opens: the film's pattern, which encodes nothing and has no address.
      if (url.pathname === '/api/pairing/qr') {
        return route.fulfill({ json: { ...film.pairingCodes, name: 'Studio PC', codes: film.pairingCodes.codes.map((code) => ({ ...code, address: '' })) } });
      }
      // Saved settings stay for the rest of the tour.
      if (url.pathname === '/api/config') {
        state.scene = { ...state.scene, config: { ...state.scene.config, ...route.request().postDataJSON() } };
        return route.fulfill({ json: { status: true, restart_required: false, warning: null } });
      }
      if (url.pathname === '/api/privacy-curtain/mode') {
        let body = {};
        try { body = route.request().postDataJSON() || {}; } catch { /* ignore */ }
        const mode = body.mode || 'off';
        state.scene = {
          ...state.scene,
          curtainMode: mode,
          curtain: { status: true, mode, active: mode !== 'off', emergency_dismissed: false, can_toggle: true, monitors_covered: mode !== 'off' ? 1 : 0 },
        };
        return route.fulfill({ json: state.scene.curtain });
      }
      if (url.pathname === '/api/privacy-curtain/dismiss') {
        state.scene = {
          ...state.scene,
          curtainMode: 'off',
          curtain: { status: true, mode: 'off', active: false, emergency_dismissed: true, can_toggle: true, monitors_covered: 0 },
        };
        return route.fulfill({ json: state.scene.curtain });
      }
      if (url.pathname === '/api/workstations') {
        let body = {};
        try { body = route.request().postDataJSON() || {}; } catch { /* ignore */ }
        const current = state.scene.agent || { ...mcpAgentReady };
        let nextAgent = current;
        if (body.action === 'approve_agent') {
          nextAgent = { ...mcpAgentActive };
        } else if (body.action === 'pause_agent') {
          nextAgent = { ...current, active: false, paused: true, awaiting_approval: false, killed: false };
        } else if (body.action === 'takeover_agent') {
          nextAgent = { ...current, active: false, paused: false, awaiting_approval: false, killed: true,
            recent_actions: [...current.recent_actions, { ...mcpTakenOver, timestamp_ms: Date.now() }] };
        } else if (body.action === 'deny_agent') {
          nextAgent = { ...current, active: false, paused: false, awaiting_approval: false, killed: false, recent_actions: [] };
        } else if (body.action === 'reset_agent') {
          nextAgent = { ...mcpAgentReady };
        }
        state.scene = { ...state.scene, agent: nextAgent };
        return route.fulfill({ json: { status: true, agent: nextAgent } });
      }
      return route.fulfill({ json: { status: true } });
    }
    const cover = /^\/api\/apps\/([a-z0-9-]+)\/cover$/.exec(url.pathname);
    if (cover) {
      const file = coverFile(cover[1]);
      if (!file) return route.fulfill({ status: 404, body: '' });
      return route.fulfill({ contentType: file.endsWith('.jpg') ? 'image/jpeg' : 'image/webp', body: fs.readFileSync(file) });
    }
    return route.fulfill({ json: reply(url) });
  });
  return { context, page, errors };
}

/** Where a part starts and ends on the page, however far the page is scrolled. */
const extent = (locator) => locator.evaluate((node) => {
  const box = node.getBoundingClientRect();
  return { left: box.left, right: box.right, top: box.top + scrollY, bottom: box.bottom + scrollY };
});

/** Sizes the window so the picture runs from `still.from` (or the page's top) to right after `still.to`. */
async function frame(page, still) {
  // Panels stand 24 pixels apart: less than that shows nothing of the one before.
  const margin = 20;
  let size = page.viewportSize();
  if (still.to) {
    // The page reflows with the width, so the size settles in a few rounds.
    for (let round = 0; round < 4; round++) {
      const { bottom } = await extent(still.to(page));
      const start = still.from && !still.crop ? (await extent(still.from(page))).top - margin : 0;
      // The tab bar of a narrow window lies over its last rows, so a crop leaves room for it.
      const wanted = Math.max(still.min ?? 760, Math.ceil(bottom - Math.max(0, start)) + (still.crop ? 120 : still.after ?? 16));
      const height = Math.min(still.window ? 4000 : 1040, wanted);
      size = { width: still.window ?? Math.round(height * 1.6), height };
      await page.setViewportSize(size);
      await page.waitForTimeout(150);
    }
  }
  const top = still.from && !still.crop ? (await extent(still.from(page))).top - margin : 0;
  await page.evaluate((y) => window.scrollTo(0, y), Math.max(0, top));
  return size;
}

/** The part of the page from `still.from` to `still.to`, with the page's own space around it. */
async function cropped(page, still) {
  const pad = still.pad ?? 24;
  const [from, to] = [await extent(still.from(page)), await extent(still.to(page))];
  const left = Math.min(from.left, to.left) - pad;
  // `above` and `below` are less where the part before or after would show.
  const top = Math.max(0, from.top - (still.above ?? pad));
  return { x: left, y: top, width: Math.max(from.right, to.right) + pad - left, height: to.bottom + (still.below ?? pad) - top };
}

async function shootStills(browser, base) {
  const dir = path.join(out, 'stills');
  fs.mkdirSync(dir, { recursive: true });
  // README_STILLS=home,games takes only those, README_THEMES=dark only that theme.
  const pages = process.env.README_STILLS?.split(',') ?? README_STILLS;
  const themes = process.env.README_THEMES?.split(',') ?? ['dark', 'light'];
  const wrong = pages.find((name) => !stills[name]);
  if (wrong) throw new Error(`There is no still called ${wrong}`);
  const jobs = themes.flatMap((theme) => pages.filter((name) => !stills[name].guide || theme === 'dark').map((name) => ({ theme, name })));
  // A few pages of the one browser at a time: most of a picture's time is waiting for the page to settle.
  await Promise.all(Array.from({ length: 3 }, async () => {
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const { theme, name } = job;
      const still = stills[name];
      const state = { scene: still.scene };
      const window = still.phone ? { ...PHONE, scale: 3 } : { width: still.window ?? 1440, height: 900, scale: still.scale ?? 2 };
      const { context, page, errors } = await open(browser, base, { ...window, theme }, state);
      await page.goto(base + still.path);
      await page.waitForLoadState('networkidle');
      await page.addStyleTag({ content: film.HIDE_VERSION });
      if (still.act) await still.act(page);
      const size = await frame(page, still);
      // Park the pointer in the top-left corner outside any nav link so nothing shows a hover ring.
      await page.mouse.move(4, 4);
      await page.waitForTimeout(900);
      const file = path.join(dir, `${name}-${theme}.png`);
      if (still.element) {
        const pad = still.pad ?? 24;
        const box = await still.element(page).boundingBox();
        const width = box.width + 2 * pad;
        const height = width * still.guide[1] / still.guide[0];
        await page.setViewportSize({ width: size.width, height: Math.ceil(box.y - pad + height) });
        await page.waitForTimeout(600);
        await page.screenshot({ path: file, clip: { x: box.x - pad, y: box.y - pad, width, height } });
      } else {
        await page.screenshot({ path: file, fullPage: !!process.env.README_FULL, ...(still.crop ? { clip: await cropped(page, still) } : {}) });
      }
      await context.close();
      if (errors.length) throw new Error(`${name}: ${errors.join('; ')}`);
      console.log(`Wrote ${file} (${size.width}x${size.height})`);
    }
  }));
}

/** The optional Decky Loader panel, as `npm run preview` in rust/decky builds it, with this page's games and devices. */
async function shootDecky(browser) {
  const preview = path.join(film.repo, 'rust', 'decky', 'out', 'preview.html');
  if (!fs.existsSync(preview)) throw new Error('Build the panel first: cd rust/decky && npm ci && npm run preview');
  const dir = path.join(out, 'decky');
  fs.mkdirSync(dir, { recursive: true });
  const context = await browser.newContext({ viewport: { width: 400, height: 720 }, deviceScaleFactor: 3, colorScheme: 'dark', locale: 'en-US' });
  // The preview's stand-in for the backend answers get_state; the picture shows its own made-up stream instead.
  await context.addInitScript(() => {
    const name = '__DECKY_SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED_deckyLoaderAPIInit';
    const state = { host: 'Steam Deck', app: 'Redline', version: '', addresses: ['192.0.2.7'],
      devices: [{ name: 'Living room TV', uuid: 'a', connected: true, enabled: true }, { name: 'Phone', uuid: 'b', connected: false, enabled: true }],
      streams: [{ uuid: 'a', device_name: 'Living room TV', width: 1280, height: 800, fps: 60, video_format: 1,
        encoder_bitrate_kbps: 20000, encoder: 'VA-API', hdr: false }] };
    // The preview draws the panel without its title, which Decky puts above it, beside the way back.
    let show;
    Object.defineProperty(window, 'showPlugin', { configurable: true, get: () => show, set: (given) => {
      show = (plugin) => {
        given(plugin);
        const bar = document.createElement('header');
        bar.style.cssText = 'display:flex;align-items:center;gap:14px;padding:15px 16px 13px;font-size:18px;font-weight:700;box-shadow:0 1px 0 #2a3440';
        bar.innerHTML = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#afbfce" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12H5M11 6l-6 6 6 6"/></svg>';
        document.querySelector('main').before(bar);
        window.ReactDOM.createRoot(bar.appendChild(document.createElement('div'))).render(plugin().titleView);
      };
    } });
    let api;
    Object.defineProperty(window, name, { configurable: true, get: () => api, set: (given) => {
      api = { connect: (version) => {
        const real = given.connect(version);
        return { ...real, callable: (method) => async (...args) => ({ ...await real.callable(method)(...args), ...(method === 'get_state' ? state : {}) }) };
      } };
    } });
  });
  const page = await context.newPage();
  await page.goto(`${pathToFileURL(preview).href}#live`);
  await page.getByRole('button', { name: 'Disconnect viewer' }).waitFor({ timeout: 10_000 });
  // The build version is left out, as on the console's pictures.
  await page.evaluate(() => {
    for (const line of document.querySelectorAll('.desc')) if (line.childElementCount === 0) line.textContent = line.textContent.replace(/ · $/, '');
  });
  await page.getByText('Rubylight', { exact: true }).waitFor();
  // As much room below the last button as at its sides, and nothing below that.
  await page.addStyleTag({ content: 'main { min-height: 0; padding-bottom: 14px; } html { background: #171d25; }' });
  await page.waitForTimeout(300);
  const file = path.join(dir, 'panel.png');
  const end = await page.locator('main').boundingBox();
  await page.setViewportSize({ width: 400, height: Math.ceil(end.y + end.height) });
  await page.screenshot({ path: file });
  await context.close();
  console.log(`Wrote ${file}`);
}

const dataUrl = (file) => `data:image/${file.endsWith('.jpg') ? 'jpeg' : 'webp'};base64,${fs.readFileSync(file).toString('base64')}`;

/** The players, /play and /guest, against the fake host the console's own screenshots use, with the README's games. */
async function shootBrowser(browser, base) {
  const dir = path.join(out, 'browser');
  fs.mkdirSync(dir, { recursive: true });
  const shelf = ['redline', 'ashen-crown', 'starfall-vanguard', 'tidebound', 'pip-and-bloom', 'chrome-syndicate'];
  const content = {
    state: 'stream', host: 'Studio PC',
    games: shelf.map((id) => ({ id, title: library.find((game) => game.uuid === id).name, running: id === 'redline', cover: dataUrl(coverFile(id)) })),
    picture: dataUrl(path.join(film.repo, 'client/site/assets/redline.webp')),
    // The window's shape, so the picture fills it.
    size: [1728, 1080],
    decodes: ['video/H265', 'video/AV1', 'video/H264'],
  };
  const visit = async (name, address, install, act) => {
    if (process.env.README_BROWSER && !process.env.README_BROWSER.split(',').includes(name)) return;
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2, colorScheme: 'dark', locale: 'en-US' });
    await context.addInitScript(fakeStream.install, install);
    const page = await context.newPage();
    page.setDefaultTimeout(TIMEOUT ?? 30_000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    page.on('response', (response) => { if (response.status() >= 400) errors.push(`${response.status()} ${response.url()}`); });
    await page.goto(base + address);
    await page.waitForLoadState('networkidle');
    try {
      await act(page);
    } catch (error) {
      const words = (await page.locator('body').innerText()).slice(0, 400);
      throw new Error(`${name}: ${error.message}\nThe page says: ${words}\n${errors.join('\n')}`);
    }
    const file = path.join(dir, `browser-${name}.png`);
    await page.screenshot({ path: file });
    await context.close();
    console.log(`Wrote ${file}`);
  };
  // The stream menu over the running game.
  await visit('play', '/play/', { ...content, stats: { fps: 60, bytesPerSecond: 2_800_000, codec: 'video/AV1' } }, async (page) => {
    await page.getByRole('button', { name: 'Redline, running' }).click();
    // Two looks at the stream, so the figures are there.
    await page.waitForTimeout(2600);
    await page.keyboard.down('Escape');
    await page.getByRole('dialog', { name: 'Stream menu' }).waitFor();
    await page.keyboard.up('Escape');
    await page.waitForTimeout(500);
  });
  // A friend in the game, with the bar and the figures at the top.
  await visit('guest', '/guest/#0123456789abcdef0123456789abcdef', { ...content, stats: { fps: 60, bytesPerSecond: 2_800_000, codec: 'video/AV1' } }, async (page) => {
    await page.getByRole('button', { name: /^Join/ }).click();
    await page.waitForTimeout(2600);
    // The pointer keeps the bar awake.
    await page.mouse.move(640, 24);
    await page.waitForTimeout(450);
  });
}

// A pointer drawn into the page: a headless browser has none, and the tour is easier to follow with one.
const POINTER = () => {
  const dot = document.createElement('div');
  dot.id = 'tour-pointer';
  dot.style.cssText = 'position:fixed;left:0;top:0;width:22px;height:22px;margin:-11px 0 0 -11px;border-radius:50%;'
    + 'background:rgba(255,255,255,.28);border:2px solid rgba(255,255,255,.9);box-shadow:0 1px 6px rgba(0,0,0,.5);'
    + 'pointer-events:none;z-index:2147483647;opacity:0;transition:transform .12s ease,opacity .2s ease;will-change:left,top';
  const place = () => document.body && !dot.isConnected && document.body.append(dot);
  document.addEventListener('DOMContentLoaded', place);
  place();
  addEventListener('mousemove', (event) => { place(); dot.style.left = `${event.clientX}px`; dot.style.top = `${event.clientY}px`; }, true);
  addEventListener('mousedown', () => { dot.style.transform = 'scale(.7)'; }, true);
  addEventListener('mouseup', () => { dot.style.transform = ''; }, true);
  window.showTourPointer = () => { dot.style.opacity = 1; };
};

// A README shows a film about 840 pixels wide, so its window is smaller than the stills' and its words stay readable.
const FILM = { width: 1152, height: 720, scale: 1.25 };
/** Everything in a film takes this much longer and is sped up afterwards, so a busy PC still draws every movement. */
const SLOW = Number(process.env.README_SLOW || 2);

/** A screencast leaves out the scale a page emulates, so the films' browser itself runs at that scale. */
async function withFilmBrowser(browser, run) {
  const filming = await browser.browserType().launch({ ...film.LAUNCH, args: [`--force-device-scale-factor=${FILM.scale}`] });
  try {
    await run(filming);
  } finally {
    await filming.close();
  }
}

/** What FFmpeg's concat reader takes: each frame and its seconds. The last one is named again, or its time is lost. */
function writeFrames(dir, shots) {
  const lines = shots.map(([file, seconds]) => `file '${file}'\nduration ${Math.max(0.001, seconds).toFixed(4)}`);
  fs.writeFileSync(path.join(dir, 'frames.txt'), `${[...lines, `file '${shots.at(-1)[0]}'`].join('\n')}\n`);
}

/** Films `script` on the console's page `address`, after a visit to `others`, whose code is then there. */
async function recordScreencast(filming, base, subdir, scene, [address, ...others], script) {
  const dir = path.join(out, subdir);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  const state = { scene };
  const { context, page, errors } = await open(filming, base, { ...FILM, theme: 'dark' }, state);
  await context.addInitScript(POINTER);
  // The pages were compiled by the first visit: a control that is not there soon is a mistake in the script.
  page.setDefaultTimeout(TIMEOUT ?? 30_000);

  // The pointer starts beside the content, not on it.
  let at = { x: 300, y: 600 };
  const pause = (ms) => page.waitForTimeout(ms * SLOW);
  const showPointer = () => page.evaluate(() => window.showTourPointer());
  // By the clock, not by steps, so a move takes as long on a busy PC.
  const glide = async (x, y, ms = 480) => {
    await showPointer();
    const [from, began] = [at, Date.now()];
    for (let p = 0; p < 1;) {
      p = Math.min(1, (Date.now() - began) / (ms * SLOW));
      const e = p * p * (3 - 2 * p);
      await page.mouse.move(from.x + (x - from.x) * e, from.y + (y - from.y) * e);
      await page.waitForTimeout(8);
    }
    at = { x, y };
  };
  const middle = async (locator) => {
    const box = await locator.first().boundingBox();
    if (!box) throw new Error(`${subdir}: lost an element to click`);
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  };
  /** Brings a control into view and the pointer onto it. */
  const point = async (locator) => {
    await locator.first().scrollIntoViewIfNeeded();
    await pause(120);
    const { x, y } = await middle(locator);
    await glide(x, y);
    await pause(100);
  };
  const click = async (locator, wait = 1400) => {
    await point(locator);
    await page.mouse.down();
    await pause(80);
    await page.mouse.up();
    await pause(wait);
  };
  /** The end of a scene: the link is pressed, and the next scene starts on its page. */
  const leave = async (locator) => {
    await point(locator);
    await page.mouse.down();
    await pause(90);
  };
  /** Off the control that was just pressed, so the picture that stays shows its words. */
  const aside = () => glide(at.x - 60, at.y + 90);
  const type = (text) => page.keyboard.type(text, { delay: 100 * SLOW });
  const scrollToNode = async (locator, margin, ms = 800) => {
    await locator.first().evaluate((node, [m, time]) => new Promise((done) => {
      const from = scrollY;
      const way = Math.max(0, node.getBoundingClientRect().top + from - m) - from;
      const began = performance.now();
      const step = () => {
        const p = Math.min(1, (performance.now() - began) / time);
        window.scrollTo(0, from + way * p * p * (3 - 2 * p));
        if (p < 1) requestAnimationFrame(step); else done();
      };
      step();
    }), [margin, 600 * SLOW]);
    await pause(ms);
  };
  const nav = (name) => page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name, exact: true });

  const frames = [];
  const keep = (time, jpeg) => {
    const name = `frame-${String(frames.length).padStart(5, '0')}.jpg`;
    frames.push({ name, time });
    fs.writeFileSync(path.join(dir, name), jpeg);
  };
  const cdp = await context.newCDPSession(page);
  cdp.on('Page.screencastFrame', (frame) => {
    keep(frame.metadata.timestamp, Buffer.from(frame.data, 'base64'));
    cdp.send('Page.screencastFrameAck', { sessionId: frame.sessionId }).catch(() => {});
  });
  /** Films from here on, with the pointer where the scene before left it. A film's first scene shows none until it moves. */
  const start = async (locator) => {
    if (locator) {
      at = await middle(locator);
      await showPointer();
    }
    await page.mouse.move(at.x, at.y);
    await pause(300);
    await cdp.send('Animation.enable');
    await cdp.send('Animation.setPlaybackRate', { playbackRate: 1 / SLOW });
    // A page that stands still sends nothing, so the first frame is a picture of its own.
    const first = await page.screenshot({ type: 'jpeg', quality: 94 });
    keep(Date.now() / 1000, first);
    // The film has 30 frames a second, half of what the page draws.
    await cdp.send('Page.startScreencast', { format: 'jpeg', quality: 94, maxWidth: FILM.width * FILM.scale, maxHeight: FILM.height * FILM.scale, everyNthFrame: 2 });
  };

  await page.goto(base + address);
  await page.waitForLoadState('networkidle');
  for (const next of others.length ? [...others, address] : []) {
    await page.evaluate((to) => { history.pushState(null, '', to); dispatchEvent(new PopStateEvent('popstate')); }, next);
    await pause(300);
    await page.waitForLoadState('networkidle');
    await page.getByText('Loading page…').waitFor({ state: 'hidden' });
  }
  await page.addStyleTag({ content: film.HIDE_VERSION });
  await demo(page.getByRole('link', { name: 'Rubylight', exact: true }));
  await pause(600);
  await script({ page, state, pause, click, leave, aside, type, scrollToNode, nav, start });

  // A page that stands still sends no frames, so the last one lasts until now.
  const end = Date.now() / 1000;
  await cdp.send('Page.stopScreencast');
  await pause(200);
  await context.close();
  if (errors.length) throw new Error(`${subdir}: ${errors.join('; ')}`);
  const shots = frames.map(({ name, time }, i) => [name, ((frames[i + 1]?.time ?? end) - time) / SLOW]);
  writeFrames(dir, shots);
  console.log(`Wrote ${frames.length} frames to ${dir}`);
  return shots;
}

/** The scenes of a film do not need each other, so they are filmed side by side and then joined. */
async function shootFilm(filming, base, name, scenes) {
  const dir = path.join(out, name);
  fs.rmSync(dir, { recursive: true, force: true });
  const shots = await Promise.all(scenes.map(([scene, pages, script], i) => recordScreencast(filming, base, `${name}/${i + 1}`, scene, pages, script)));
  writeFrames(dir, shots.flatMap((list, i) => list.map(([file, seconds]) => [`${i + 1}/${file}`, seconds])));
}

/** One walk through the console. */
async function shootTour(filming, base) {
  const covered = { ...streaming, curtainMode: 'poster', pending: [] };
  await shootFilm(filming, base, 'tour', [
    // The game that streams: draw the privacy curtain's poster, then see where a frame's time goes.
    [{ ...streaming, pending: [] }, ['/'], async ({ page, pause, click, leave, scrollToNode, nav, start }) => {
      await start();
      await pause(1400);
      await click(page.getByRole('group', { name: 'Privacy curtain' }).getByRole('button', { name: 'Poster' }), 1000);
      await click(page.getByRole('button', { name: 'Stream details' }), 400);
      await scrollToNode(details(page), 24, 2200);
      await leave(nav('Games'));
    }],
    // The library, and one game's own settings.
    [covered, ['/library', '/library/ashen-crown'], async ({ page, pause, click, leave, scrollToNode, nav, start }) => {
      await start(nav('Games'));
      await pause(1400);
      await click(page.getByRole('link', { name: /Ashen Crown/ }), 1100);
      await click(page.getByRole('button', { name: 'Stream settings' }), 700);
      if (!(await page.getByLabel('Stream preset').first().isVisible())) await click(page.locator('summary').filter({ hasText: 'Custom for this game' }), 400);
      await scrollToNode(page.locator('#game-overrides'), 24, 1700);
      await leave(nav('Settings'));
    }],
    // Every setting is a search away. The ones that wait for another say which, and wake up with it.
    [covered, ['/settings'], async ({ page, pause, click, leave, type, nav, start }) => {
      await start(nav('Settings'));
      await pause(600);
      await click(page.getByRole('searchbox', { name: 'Search settings' }), 100);
      await type('clips');
      await pause(1500);
      await click(row('dvr_enabled')(page).getByRole('switch'), 1800);
      await click(page.getByRole('button', { name: 'Save changes' }), 1200);
      await leave(nav('Devices'));
    }],
    // A new device: scan the code, or type the PIN it shows.
    [covered, ['/devices'], async ({ page, state, pause, click, leave, nav, start }) => {
      await start(nav('Devices'));
      await pause(600);
      await click(page.getByRole('button', { name: 'Pair a device' }), 1500);
      state.scene = { ...state.scene, pending: pairing.pending };
      await pause(2300);
      await click(page.getByRole('navigation', { name: 'Main' }).locator('summary').filter({ hasText: 'Advanced' }), 400);
      await leave(nav('Troubleshoot'));
    }],
    // The displays as Windows arranges them, then the clips.
    [covered, ['/troubleshoot', '/clips'], async ({ page, pause, click, scrollToNode, nav, start }) => {
      await page.locator('#displays .stage').waitFor();
      await start(nav('Troubleshoot'));
      await pause(500);
      await scrollToNode(page.locator('#displays'), 24, 1800);
      await click(nav('Clips'), 2600);
    }],
  ]);
}

async function shootMcpDemo(filming, base) {
  const work = { ...idle, activeWork: true, config: mcpSettingsConfig };
  await shootFilm(filming, base, 'mcp-demo', [
    // What an assistant needs to connect, and the key that takes the PC back.
    [{ ...work, agent: mcpAgentReady }, ['/settings/advanced?setting=mcp_computer_use_enabled'], async ({ page, pause, leave, scrollToNode, nav, start }) => {
      await page.getByRole('region', { name: 'MCP Computer Use client setup' }).waitFor();
      await scrollToNode(part(page, 'MCP computer use'), 64, 900);
      await unfocus(page);
      await start();
      await pause(2600);
      await leave(nav('Work'));
    }],
    // An assistant asks. Nothing happens on this PC until someone approves; Take over ends it at once.
    [{ ...work, agent: mcpAgentApproval }, ['/workstations'], async ({ page, pause, click, aside, nav, start }) => {
      await start(nav('Work'));
      await pause(2000);
      await click(page.getByRole('button', { name: 'Approve', exact: true }), 1500);
      await click(page.locator('summary').filter({ hasText: 'Recent agent actions' }), 2600);
      await click(page.getByRole('button', { name: 'Take over', exact: true }), 700);
      await aside();
      await pause(2200);
    }],
  ]);
}

async function shootMcp(browser, base) {
  const size = { width: 1280, height: 720 };
  for (const theme of ['dark', 'light']) {
    const dir = path.join(out, 'mcp', theme);
    fs.rmSync(dir, { recursive: true, force: true });
    fs.mkdirSync(dir, { recursive: true });
    const state = { scene: idle };
    const { context, page, errors } = await open(browser, base, { ...size, scale: 1, theme }, state);
    // Subtle crisp pointer rendered into the captured library so both agent & human motion read clearly.
    await context.addInitScript(() => {
      const dot = document.createElement('div');
      dot.id = 'mcp-demo-pointer';
      dot.style.cssText = 'position:fixed;left:-40px;top:-40px;width:20px;height:20px;margin:-10px 0 0 -10px;border-radius:50%;'
        + 'background:color-mix(in srgb, var(--agent-active-rim) 30%, transparent);border:2px solid var(--agent-active-rim);box-shadow:0 1px 6px rgba(0,0,0,.45);'
        + 'pointer-events:none;z-index:2147483647;will-change:left,top,transform,border-color,background';
      const place = () => document.body && !dot.isConnected && document.body.append(dot);
      window.__mcpSetPointer = (x, y, mode = 'agent', down = false) => {
        place();
        dot.style.left = `${x}px`;
        dot.style.top = `${y}px`;
        const colour = `var(--agent-${mode === 'human' ? 'paused' : 'active'}-rim)`;
        dot.style.borderColor = colour;
        dot.style.background = `color-mix(in srgb, ${colour} 32%, transparent)`;
        dot.style.transform = down ? 'scale(.72)' : 'scale(1)';
      };
      document.addEventListener('DOMContentLoaded', place);
      place();
    });
    await page.goto(`${base}/library`);
    await page.waitForLoadState('networkidle');
    await page.addStyleTag({ content: film.HIDE_VERSION });
    await page.waitForTimeout(500);

    const search = page.getByPlaceholder('Search by name');
    await search.waitFor({ state: 'visible' });
    const searchBox = await search.boundingBox();
    if (!searchBox) throw new Error('mcp: library search box not found');
    const searchPt = { x: searchBox.x + searchBox.width * 0.42, y: searchBox.y + searchBox.height / 2 };

    const entries = [];
    const snap = async (phase, durationMs) => {
      const name = `frame-${String(entries.length).padStart(4, '0')}.png`;
      await page.screenshot({ path: path.join(dir, name), type: 'png' });
      entries.push({ file: name, phase, duration_ms: durationMs });
    };
    const setPtr = async (x, y, mode = 'agent', down = false) => {
      await page.evaluate(([px, py, m, d]) => window.__mcpSetPointer(px, py, m, d), [x, y, mode, down]);
    };

    // 1. Idle / agent active on the full library.
    await setPtr(260, 440, 'agent', false);
    await snap('active_idle', 400);
    await snap('active_idle', 400);

    // 2. Agent pointer glides to the search box (smooth cubic ease).
    const startPt = { x: 260, y: 440 };
    const glideSteps = 10;
    for (let i = 1; i <= glideSteps; i++) {
      const t = i / glideSteps;
      const e = t * t * (3 - 2 * t);
      await setPtr(startPt.x + (searchPt.x - startPt.x) * e, startPt.y + (searchPt.y - startPt.y) * e, 'agent', false);
      await snap('agent_glide_search', 100);
    }

    // 3. Click search box.
    await setPtr(searchPt.x, searchPt.y, 'agent', true);
    await search.click();
    await snap('agent_click_search', 150);
    await setPtr(searchPt.x, searchPt.y, 'agent', false);
    await snap('agent_focus_search', 200);

    // 4. Type "Redline" one character at a time.
    for (const ch of 'Redline') {
      await page.keyboard.type(ch);
      await page.waitForTimeout(90);
      await snap(`agent_type_${ch.toLowerCase()}`, 140);
    }
    await page.waitForTimeout(300);
    await snap('agent_filtered', 450);

    // Locate filtered Redline card for the human takeover glide.
    const redlineCard = page.getByRole('link', { name: /Redline/ }).first();
    const cardBox = await redlineCard.boundingBox();
    const targetPt = cardBox
      ? { x: cardBox.x + cardBox.width / 2, y: cardBox.y + cardBox.height * 0.48 }
      : { x: 460, y: 310 };

    // 5. Hold while agent opens the Actions feed (composited in desktop-ui).
    await snap('agent_actions_open', 450);
    await snap('agent_actions_open', 450);
    await snap('agent_actions_open', 450);

    // 6. Human moves pointer -> immediate amber preemption!
    const preSteps = 8;
    for (let i = 1; i <= preSteps; i++) {
      const t = i / preSteps;
      const e = t * t * (3 - 2 * t);
      await setPtr(searchPt.x + (targetPt.x - searchPt.x) * e, searchPt.y + (targetPt.y - searchPt.y) * e, 'human', false);
      await snap(i === 1 ? 'human_takeover_start' : 'human_glide_redline', 120);
    }

    // 7. Human rests over Redline while paused countdown ticks down.
    for (let i = 0; i < 6; i++) {
      await snap('human_paused_hold', 420);
    }

    fs.writeFileSync(path.join(dir, 'timeline.json'), `${JSON.stringify({ width: size.width, height: size.height, theme, frames: entries }, null, 2)}\n`);
    await context.close();
    if (errors.length) throw new Error(`mcp (${theme}): ${errors.join('; ')}`);
    console.log(`Wrote ${entries.length} MCP frames to ${dir}`);
  }
}

(async () => {
  const { base, browser, close } = await film.serve();
  try {
    if (what === 'all' || what === 'stills') await shootStills(browser, base);
    if (what === 'all' || what === 'browser') await shootBrowser(browser, base);
    if (what === 'all' || what === 'decky') await shootDecky(browser);
    if (what === 'all' || what === 'tour') await withFilmBrowser(browser, (filming) => shootTour(filming, base));
    if (what === 'all' || what === 'mcp-demo') await withFilmBrowser(browser, (filming) => shootMcpDemo(filming, base));
    if (what === 'mcp') await shootMcp(browser, base);
  } finally {
    await close();
  }
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
