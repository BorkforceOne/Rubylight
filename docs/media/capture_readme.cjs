// The README's console pictures and its console tour, rendered from rust/web with
// every /api request answered here: no host is contacted.
//
// cd rust/web && npm ci && cd ../..
// node docs/media/capture_readme.cjs <outdir> [stills|tour|mcp|all]
//
// Needs Playwright and Chromium, as capture_console.cjs does (PLAYWRIGHT_MODULE,
// CHROMIUM_EXECUTABLE), and takes the made-up host, devices, games and covers from
// it. Writes <outdir>/stills/<page>-<theme>.png, light and dark at twice the pixels,
// and <outdir>/tour/frame-*.jpg with frames.txt, the list FFmpeg's concat demuxer
// reads. build_readme_media.py turns both into the files the README shows.
//
// No picture shows an address, a MAC, a PIN or a pairing code, and the build version
// is left out so the pictures stay current across releases.
const fs = require('node:fs');
const path = require('node:path');
const film = require('./capture_console.cjs');

const out = path.resolve(process.argv[2] || 'readme-media');
const what = process.argv[3] || 'all';
const now = Math.floor(Date.now() / 1000);

// The library with the launcher each game came from, so Games shows its store filters.
const sources = ['steam', 'epic', 'steam', 'gog', 'ubisoft', 'steam', 'battlenet', 'ea', 'steam', 'microsoft', 'gog', 'steam', 'epic', 'battlenet'];
const library = film.library.map((game, i) => ({
  ...game, ...(game.uuid === 'redline-avenue' ? { name: 'Redline' } : {}), 'launcher-source': sources[i], 'launcher-id': game.uuid, 'synced-by': 'launcher',
  'last-played': now - (i + 1) * 43_200,
  ...(i === 0 ? { 'config-overrides': { max_bitrate: 60000, frame_limiter_fps_limit: 120 } } : {}),
}));

// Streams that ended, newest first.
const ended = (ago, ran, device, name, app, extra) => ({
  id: `stream-${ago}`, device, device_name: name, app_id: 1, app, role: 'stream', transport: 'moonlight', codec: 'hevc',
  width: 1920, height: 1080, fps: 120, hdr: false, bitrate_kbps: 50_000, requested_bitrate_kbps: 50_000, mean_bitrate_kbps: 48_400,
  mean_fps: 119.6, p95_fps: 118.2, loss_percent: 0.02, end_reason: 'ended', end_detail: '', end_category: null,
  started_unix_ms: (now - ago - ran) * 1000, ended_unix_ms: (now - ago) * 1000, duration_ms: ran * 1000, ...extra,
});
const sessionHistory = [
  ended(900, 5_400, 'deck', 'Steam Deck', 'Ashen Crown', { width: 1280, height: 800, fps: 90, mean_fps: 89.8, p95_fps: 88.9,
    bitrate_kbps: 30_000, requested_bitrate_kbps: 30_000, mean_bitrate_kbps: 28_900 }),
  ended(22_000, 7_800, 'tv', 'Living room TV', 'Starfall Vanguard', { codec: 'av1', width: 3840, height: 2160, fps: 60, hdr: true,
    mean_fps: 59.9, p95_fps: 59.2, bitrate_kbps: 80_000, requested_bitrate_kbps: 80_000, mean_bitrate_kbps: 77_300, loss_percent: 0 }),
  ended(95_000, 2_700, 'laptop', 'Laptop', 'Redline Avenue', { codec: 'pyrowave', width: 2560, height: 1440, fps: 120,
    bitrate_kbps: 400_000, requested_bitrate_kbps: 400_000, mean_bitrate_kbps: 391_000, loss_percent: 0 }),
  ended(180_000, 4_100, 'deck', 'Steam Deck', 'Pip & Bloom', { width: 1280, height: 800, fps: 90, mean_fps: 89.7, p95_fps: 88.4,
    bitrate_kbps: 30_000, requested_bitrate_kbps: 30_000, mean_bitrate_kbps: 27_800, loss_percent: 0.11 }),
  ended(270_000, 9_300, 'tv', 'Living room TV', 'Tidebound', { codec: 'av1', width: 3840, height: 2160, fps: 60, hdr: true,
    mean_fps: 59.8, p95_fps: 58.9, bitrate_kbps: 80_000, requested_bitrate_kbps: 80_000, mean_bitrate_kbps: 76_100, loss_percent: 0.03 }),
  ended(360_000, 3_300, 'laptop', 'Laptop', 'Chrome Syndicate', { width: 2560, height: 1440, fps: 120, hdr: true,
    bitrate_kbps: 60_000, requested_bitrate_kbps: 60_000, mean_bitrate_kbps: 57_200, loss_percent: 0.05 }),
];

// The running stream, with the stutter report the stream card reads.
const stream = {
  ...film.streamOf('deck', 'Handheld'),
  stutter: { windows: 507, pictures: 304_200, late_pictures: 212, lost_ms: 498, dominant: 'encode',
    stages: [{ id: 'encode', lost_ms: 334, percent: 67 }, { id: 'send', lost_ms: 110, percent: 22 }, { id: 'capture', lost_ms: 54, percent: 11 }],
    not_measured: ['game', 'network', 'decode', 'present'] },
};

// Wake-on-LAN set up, as Settings reports it, with no adapter address to show.
const power = {
  status: true,
  wake: { revision: 1, primary: '', targets: [
    { mac: '', kind: 'ethernet', connected: true, route: true, broadcasts: [], state: 'ready',
      checks: [{ id: 'wake_enabled', state: 'ok' }, { id: 'magic_packet', state: 'ok' }, { id: 'magic_packet_only', state: 'ok' }] },
  ], system: { sleep: 's3', modern_standby: false, hibernate: true, fast_startup: 'active', shutdown_wake: 'firmware_unknown' } },
  idle_sleep: { state: 'off', minutes: 0, reason: '', remaining_seconds: 0 },
  last_sleep: null,
  fix: { running: false, changes: [], skipped: [], error: null, fast_startup_off_offered: false, last: null },
};

// Stream DVR: the replay buffer of the running stream and the clips saved from earlier ones, newest first.
const GB = 1024 ** 3;
const clip = (ago, app_title, seconds, kind, extra = {}) => ({
  id: `clip-${String(ago).padStart(8, '0')}`, app_title, created_unix_ms: (now - ago) * 1000, duration_ms: seconds * 1000,
  width: 2560, height: 1440, fps: 120, codec: 'hevc', hdr: true, container: 'mp4', size_bytes: Math.round(seconds * 7_300_000),
  kind, recovered: false, ...extra,
});
const clips = [
  clip(420, 'Ashen Crown', 60, 'replay'),
  clip(2_700, 'Ashen Crown', 30, 'replay'),
  clip(23_400, 'Starfall Vanguard', 312, 'manual', { width: 3840, height: 2160, fps: 60, codec: 'av1', size_bytes: 1_610_000_000 }),
  clip(97_000, 'Redline Avenue', 90, 'replay', { hdr: false, codec: 'h264' }),
  clip(183_000, 'Pip & Bloom', 45, 'replay', { width: 1280, height: 800, fps: 90, hdr: false }),
];
const clipBytes = clips.reduce((sum, c) => sum + c.size_bytes, 0);
const dvr = (streaming) => ({
  enabled: true, state: streaming ? 'armed' : 'off', reason: streaming ? 'none' : 'not_streaming',
  ring_buffered_secs: streaming ? 120 : 0, ring_capacity_secs: 120, recording: false, recording_elapsed_secs: 0,
  quota_used_bytes: clipBytes, quota_limit_bytes: 20 * GB, clips_dir_available: true, container: 'mp4',
  clips_dir: 'D:\\Clips',
});

// Displays as Windows arranges them: a monitor on the desk and the virtual display a stream uses.
const displays = [
  { device_id: 'desk', display_name: 'DISPLAY1', friendly_name: 'Desk monitor', hdr_supported: true, hdr_enabled: true, primary: true,
    x: 0, y: 0, width: 2560, height: 1440, refresh: 165, scale: 100, virtual: false, notes: [] },
  { device_id: 'side', display_name: 'DISPLAY2', friendly_name: 'Side monitor', hdr_supported: false, hdr_enabled: false, primary: false,
    x: -1080, y: -240, width: 1080, height: 1920, refresh: 60, scale: 100, virtual: false, notes: [] },
  { device_id: 'virtual', display_name: 'DISPLAY3', friendly_name: 'Rubylight virtual display', hdr_supported: true, hdr_enabled: true,
    primary: false, x: 2560, y: 0, width: 1280, height: 800, refresh: 90, scale: 100, virtual: true, notes: [] },
];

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
    setup_message: 'Workstation Mode is ready on port 55421.',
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
      { id: 'a'.repeat(64), name: 'Laptop', enabled: true, grant },
      { id: 'b'.repeat(64), name: 'Studio tablet', enabled: true, grant: { ...none, view: true } },
      { id: 'c'.repeat(64), name: 'Handheld', enabled: true, grant: none },
    ] },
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

// Sample MCP agent lease and recent redacted actions for the README demonstration stills.
const mcpAgentActions = [
  { timestamp_ms: (now - 18) * 1000, tool: 'session_status', summary: '1280x720 @ 1.0x spectator', outcome: 'allowed' },
  { timestamp_ms: (now - 14) * 1000, tool: 'screen_capture', summary: '1280x720 webp (diff 100%)', outcome: 'allowed' },
  { timestamp_ms: (now - 9) * 1000, tool: 'mouse_action', summary: 'click search (842, 42)', outcome: 'allowed' },
  { timestamp_ms: (now - 5) * 1000, tool: 'keyboard_type', summary: '"Redline"', outcome: 'allowed' },
  { timestamp_ms: (now - 2) * 1000, tool: 'wait_for_visual_change', summary: 'diff 34.2% in 180 ms', outcome: 'allowed' },
];
const mcpSettingsConfig = {
  mcp_computer_use_enabled: true,
  mcp_require_session_approval: true,
  mcp_panic_hotkey: 'Ctrl+Alt+Esc',
  mcp_human_takeover_cooldown_ms: 5000,
  mcp_max_actions_per_sec: 10,
  mcp_spectator_virtual_display: true,
};

/** `film.answer` plus the replies the README's pages read. `state` is read on every request, so a tour can change it. */
function answer(state) {
  return (url) => {
    const scene = state.scene;
    const streaming = !!(scene.streams && scene.streams.length);
    if (url.pathname === '/api/workstations') return workstations(scene.activeWork, scene.agent);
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
    if (url.pathname === '/api/display-devices') return displays;
    if (url.pathname === '/api/sessions/history') return { status: true, limit: 200, days: 90, bytes: 262_144, sessions: sessionHistory };
    if (url.pathname === '/api/logs/analysis') {
      return { status: true, findings: [], since: new Date((now - 5_400) * 1000).toISOString(), until: new Date(now * 1000).toISOString(), read_bytes: 812_544 };
    }
    if (url.pathname === '/api/neural') {
      return { accepted: true, available: true, gpu: 'AMD Radeon GPU', reason: null, found: true, enabled: false, exe: null,
        release: null, mode: null, game: null, earlier_upscaling: null, job: null };
    }
    if (url.pathname === '/api/config') return { sunshine_name: 'Studio PC', ...(scene.config || {}) };
    if (url.pathname === '/api/clients/list') {
      return { status: true, clients: [
        { ...film.clients[0], name: 'Handheld' }, { ...film.clients[1], name: 'Studio tablet' }, film.clients[2],
      ] };
    }
    if (url.pathname === '/api/metadata') {
      return { ...film.metadata, host_name: 'Studio PC',
        workstation: { enabled: true, readiness: 'ready', phase: streaming ? 'active' : 'idle',
          ...(streaming ? { controller: 'Laptop', viewers: ['Studio tablet'], viewer_count: 1 } : {}) },
        pc_address: '', pc_addresses: [],
        audio_sinks: [{ id: 'speakers', name: 'Speakers', description: '', adapter: '', default: true, virtual_sink: false }] };
    }
    if (url.pathname === '/api/power') return power;
    const reply = film.answer(scene)(url);
    // README_ROUTES=1 lists the routes no fixture answers, so a new console page shows what it still needs.
    if (process.env.README_ROUTES && reply.available === false && Object.keys(reply).length === 3) console.log(`  fallback ${url.pathname}`);
    return reply;
  };
}

const coopEntry = { ...library.find((game) => game.name === film.coopGame), uuid: 'turbo-critters-coop', name: `${film.coopGame} (Co-op)` };
const idle = { apps: library };
const streaming = { apps: library, streams: [stream], app: 'Redline' };
// A second paired device joined the running game as a guest, and a third asks to.
const guests = { ...streaming, guests: {
  guests: [{ id: 1, name: 'Laptop', permission: 'controller', streaming: true, since: now - 1_260, expires: null }],
  waiting: [{ id: 2, name: 'Pixel 9 Pro', seconds_left: 48 }],
} };
const openPanel = (title) => async (page) => {
  await page.locator(`details:has(> summary .title:text-is("${title}")) > summary`).click();
};
// Each still: the console page, the mocked state and what to open before the picture.
const stills = {
  home: { path: '/', scene: idle },
  // Home while a device streams: the live stage.
  stream: { path: '/', scene: streaming },
  details: { path: '/', scene: streaming,
    act: (page) => page.getByRole('button', { name: /Stream details/ }).first().click() },
  games: { path: '/library', scene: idle },
  game: {
    path: '/library/ashen-crown', scene: idle,
    act: async (page) => {
      await openPanel('Stream overrides')(page);
      await page.evaluate(() => window.scrollTo(0, 0));
    },
  },
  'add-games': {
    path: '/library/import', scene: idle,
    act: async (page) => {
      for (const name of ['Redline Avenue', 'Skyline Strikers', 'Tidebound']) {
        await page.getByRole('checkbox', { name: new RegExp(`^Add ${name} from`) }).check();
      }
      await page.evaluate(() => window.scrollTo(0, 0));
    },
  },
  workstations: { path: '/workstations', scene: idle },
  access: { path: '/workstations', scene: idle, top: '#device-access', margin: 86,
    act: (page) => page.getByRole('button', { name: 'Edit access for Laptop' }).click() },
  active: { path: '/workstations', scene: { ...idle, activeWork: true }, top: '.session-panel', margin: 86 },
  'mcp-settings': { path: '/settings/advanced?setting=mcp_computer_use_enabled', scene: { ...idle, config: mcpSettingsConfig },
    top: '[data-setting="mcp_computer_use_enabled"], #setting-mcp_computer_use_enabled, section:has-text("MCP computer use")', margin: 64,
    act: async (page) => {
      const el = page.locator('#setting-mcp_computer_use_enabled, [data-key="mcp_computer_use_enabled"], label:has-text("Allow MCP Computer Use")').first();
      if (await el.count()) {
        await el.scrollIntoViewIfNeeded();
        await page.evaluate(() => window.scrollBy(0, -80));
      }
    } },
  'mcp-active': { path: '/workstations',
    scene: { ...idle, activeWork: true, agent: { active: true, paused: false, hotkey: 'Ctrl+Alt+Esc', recent_actions: mcpAgentActions } },
    top: '.agent-live-panel, .session-panel', margin: 64,
    act: async (page) => {
      const details = page.locator('.agent-actions-details > summary').first();
      await details.waitFor({ state: 'visible' });
      await details.click();
    } },
  settings: { path: '/settings', scene: idle },
  devices: { path: '/devices', scene: { ...idle, pending: [{ uniqueid: 'phone', name: 'Phone', age_seconds: 6 }] } },
  sessions: { path: '/sessions', scene: idle },
  guests: { path: '/', scene: guests },
  clips: { path: '/clips', scene: streaming },
  displays: { path: '/troubleshoot', scene: idle },
  coop: { path: '/', scene: { apps: [...library, coopEntry], streams: film.coopStreams, app: coopEntry.name, coop: film.coop },
    top: 'section.panel:has(ul.seats)' },
};

async function open(browser, base, { width, height, scale, theme }, state) {
  // English dates and numbers, whatever the capturing PC's language.
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, colorScheme: theme, locale: 'en-US' });
  await context.addInitScript((value) => {
    try { localStorage.setItem('butterpollo.theme', value); } catch { /* the console falls back to system */ }
  }, theme);
  const page = await context.newPage();
  // Vite compiles a page's modules on first use, which can take a while under parallel build load.
  page.setDefaultTimeout(90000);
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
      return route.fulfill({ json: { status: true } });
    }
    const cover = /^\/api\/apps\/([a-z0-9-]+)\/cover$/.exec(url.pathname);
    if (cover) {
      const file = cover[1] === 'redline-avenue'
        ? path.join(film.repo, 'client/site/assets/redline.webp')
        : path.join(film.covers, `${cover[1].replace(/-coop$/, '')}.webp`);
      if (!fs.existsSync(file)) return route.fulfill({ status: 404, body: '' });
      return route.fulfill({ contentType: 'image/webp', body: fs.readFileSync(file) });
    }
    return route.fulfill({ json: reply(url) });
  });
  return { context, page, errors };
}

async function shootStills(browser, base) {
  const dir = path.join(out, 'stills');
  fs.mkdirSync(dir, { recursive: true });
  const pages = process.env.README_STILLS?.split(',') ?? [
    'home', 'stream', 'details', 'games', 'game', 'workstations', 'access', 'active', 'devices', 'settings',
  ];
  for (const theme of ['dark', 'light']) {
    for (const [name, still] of Object.entries(stills)) {
      // README_STILLS=home,games takes only those again.
      if (!pages.includes(name)) continue;
      const state = { scene: still.scene };
      const { context, page, errors } = await open(browser, base, { width: 1440, height: 900, scale: 2, theme }, state);
      await page.goto(base + still.path);
      await page.waitForLoadState('networkidle');
      await page.addStyleTag({ content: film.HIDE_VERSION });
      if (still.act) await still.act(page);
      // `top` names what the picture starts at, `margin` pixels below the window's edge (28 unless set).
      if (still.top) {
        await page.locator(still.top).first().evaluate((node, margin) => scrollTo(0, node.getBoundingClientRect().top + scrollY - margin), still.margin ?? 28);
      }
      // Park the pointer in the top-left corner outside any nav link so nothing shows a hover ring.
      await page.mouse.move(4, 4);
      await page.waitForTimeout(900);
      const file = path.join(dir, `${name}-${theme}.png`);
      await page.screenshot({ path: file, fullPage: !!process.env.README_FULL });
      await context.close();
      if (errors.length) throw new Error(`${name}: ${errors.join('; ')}`);
      console.log(`Wrote ${file}`);
    }
  }
}

// A pointer drawn into the page: a headless browser has none, and the tour is easier to follow with one.
const POINTER = () => {
  const dot = document.createElement('div');
  dot.id = 'tour-pointer';
  dot.style.cssText = 'position:fixed;left:0;top:0;width:22px;height:22px;margin:-11px 0 0 -11px;border-radius:50%;'
    + 'background:rgba(255,255,255,.28);border:2px solid rgba(255,255,255,.9);box-shadow:0 1px 6px rgba(0,0,0,.5);'
    + 'pointer-events:none;z-index:2147483647;transition:transform .12s ease;will-change:left,top';
  const place = () => document.body && !dot.isConnected && document.body.append(dot);
  document.addEventListener('DOMContentLoaded', place);
  place();
  addEventListener('mousemove', (event) => { place(); dot.style.left = `${event.clientX}px`; dot.style.top = `${event.clientY}px`; }, true);
  addEventListener('mousedown', () => { dot.style.transform = 'scale(.7)'; }, true);
  addEventListener('mouseup', () => { dot.style.transform = ''; }, true);
};

async function shootTour(browser, base) {
  const dir = path.join(out, 'tour');
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  const size = { width: 1280, height: 800 };
  const state = { scene: idle };
  const { context, page, errors } = await open(browser, base, { ...size, scale: 1, theme: 'dark' }, state);
  await context.addInitScript(POINTER);
  await page.goto(`${base}/`);
  await page.waitForLoadState('networkidle');
  await page.addStyleTag({ content: film.HIDE_VERSION });
  let at = { x: 640, y: 620 };
  await page.mouse.move(at.x, at.y);
  await page.waitForTimeout(800);

  // Chrome hands over a frame whenever the page changes; frames.txt keeps how long each one stayed.
  const cdp = await context.newCDPSession(page);
  const frames = [];
  cdp.on('Page.screencastFrame', async (frame) => {
    const name = `frame-${String(frames.length).padStart(5, '0')}.jpg`;
    frames.push({ name, time: frame.metadata.timestamp });
    fs.writeFileSync(path.join(dir, name), Buffer.from(frame.data, 'base64'));
    await cdp.send('Page.screencastFrameAck', { sessionId: frame.sessionId }).catch(() => {});
  });
  await cdp.send('Page.startScreencast', { format: 'jpeg', quality: 96, maxWidth: size.width, maxHeight: size.height, everyNthFrame: 1 });

  const pause = (ms) => page.waitForTimeout(ms);
  const glide = async (x, y, ms = 550) => {
    const steps = Math.max(1, Math.round(ms / 16));
    for (let i = 1; i <= steps; i++) {
      const p = i / steps;
      const e = p * p * (3 - 2 * p);
      await page.mouse.move(at.x + (x - at.x) * e, at.y + (y - at.y) * e);
      await pause(16);
    }
    at = { x, y };
  };
  const click = async (locator, wait = 1500) => {
    const target = locator.first();
    await target.scrollIntoViewIfNeeded();
    const box = await target.boundingBox();
    if (!box) throw new Error('the tour lost an element it clicks');
    await glide(box.x + box.width / 2, box.y + box.height / 2);
    await pause(140);
    await page.mouse.down();
    await pause(90);
    await page.mouse.up();
    await pause(wait);
  };
  const scroll = async (top, ms = 900) => {
    await page.evaluate(([y]) => (document.scrollingElement || document.documentElement).scrollTo({ top: y, behavior: 'smooth' }), [top]);
    await pause(ms);
  };
  // Scrolls until `selector` starts `margin` pixels below the window's top edge.
  const scrollToNode = async (selector, margin, ms = 900) => {
    const top = await page.locator(selector).first().evaluate((node, m) => node.getBoundingClientRect().top + scrollY - m, margin);
    await scroll(Math.max(0, top), ms);
  };
  const nav = (name) => page.locator('aside').getByRole('link', { name, exact: true });
  // Follow the same settings cascade and separate Work permissions shown in the stills.
  await pause(1500);
  await click(nav('Games'), 1300);
  await click(page.getByRole('link', { name: /Ashen Crown/ }), 1100);
  await click(page.locator('#game-overrides > summary'), 2100);
  await click(nav('Settings'), 2100);
  await click(nav('Devices'), 1900);
  await click(nav('Workstations'), 1500);
  await click(page.getByRole('button', { name: 'Edit access for Laptop' }), 500);
  await scrollToNode('#device-access', 76, 2300);
  state.scene = { ...streaming, activeWork: true };
  await click(nav('Home'), 2000);
  await click(page.getByRole('button', { name: /Stream details/ }), 2100);
  await click(nav('Workstations'), 900);
  await scrollToNode('.session-panel', 78, 2600);

  await cdp.send('Page.stopScreencast');
  await pause(200);
  const end = frames.length ? frames[frames.length - 1].time + 0.4 : 0;
  const list = frames.map((frame, i) => {
    const next = i + 1 < frames.length ? frames[i + 1].time : end;
    return `file '${frame.name}'\nduration ${Math.max(0.001, next - frame.time).toFixed(4)}`;
  });
  // The concat demuxer needs the last file named twice to honour its duration.
  if (frames.length) list.push(`file '${frames[frames.length - 1].name}'`);
  fs.writeFileSync(path.join(dir, 'frames.txt'), `${list.join('\n')}\n`);
  await context.close();
  if (errors.length) throw new Error(`tour: ${errors.join('; ')}`);
  console.log(`Wrote ${frames.length} frames to ${dir}`);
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
        + 'background:rgba(45,212,191,.30);border:2px solid #2dd4bf;box-shadow:0 1px 6px rgba(0,0,0,.45);'
        + 'pointer-events:none;z-index:2147483647;will-change:left,top,transform,border-color,background';
      const place = () => document.body && !dot.isConnected && document.body.append(dot);
      window.__mcpSetPointer = (x, y, mode = 'agent', down = false) => {
        place();
        dot.style.left = `${x}px`;
        dot.style.top = `${y}px`;
        if (mode === 'human') {
          dot.style.borderColor = '#fbbf24';
          dot.style.background = 'rgba(251,191,36,.34)';
        } else {
          dot.style.borderColor = '#2dd4bf';
          dot.style.background = 'rgba(45,212,191,.30)';
        }
        dot.style.transform = down ? 'scale(.72)' : 'scale(1)';
      };
      document.addEventListener('DOMContentLoaded', place);
      place();
    });
    await page.goto(`${base}/library`);
    await page.waitForLoadState('networkidle');
    await page.addStyleTag({ content: film.HIDE_VERSION });
    await page.waitForTimeout(500);

    const search = page.locator('input[type="search"]').first();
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

    // 1. Idle / agent active on full 14-game library.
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
    const redlineCard = page.locator('a:has-text("Redline"), button:has-text("Redline"), [href*="redline"]').first();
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
    if (what === 'all' || what === 'tour') await shootTour(browser, base);
    if (what === 'all' || what === 'mcp') await shootMcp(browser, base);
  } finally {
    await close();
  }
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
