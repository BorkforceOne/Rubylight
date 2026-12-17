import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location = new URL('http://localhost/');
globalThis.window = new EventTarget();

const server = await createTestServer();
const { render } = await server.ssrLoadModule('svelte/server');
const { ApiError, api, setCsrfToken } = await server.ssrLoadModule('/src/lib/api.ts');
const workstations = await server.ssrLoadModule('/src/lib/workstations.ts');
const WorkstationsPage = (await server.ssrLoadModule('/src/pages/Workstations.svelte')).default;
const BackgroundGames = (await server.ssrLoadModule('/src/components/workstations/BackgroundGames.svelte')).default;
const ReadinessPanel = (await server.ssrLoadModule('/src/components/workstations/ReadinessPanel.svelte')).default;
const ProfilePanel = (await server.ssrLoadModule('/src/components/workstations/ProfilePanel.svelte')).default;
const DeviceGrantCard = (await server.ssrLoadModule('/src/components/workstations/DeviceGrantCard.svelte')).default;
const ActivityPanel = (await server.ssrLoadModule('/src/components/workstations/ActivityPanel.svelte')).default;
const ActiveSessionPanel = (await server.ssrLoadModule('/src/components/workstations/ActiveSessionPanel.svelte')).default;
const IdlePolicyPanel = (await server.ssrLoadModule('/src/components/workstations/IdlePolicyPanel.svelte')).default;
const ProcessesPanel = (await server.ssrLoadModule('/src/components/workstations/ProcessesPanel.svelte')).default;
const DisplaysAndPeripheralsPanel = (await server.ssrLoadModule('/src/components/workstations/DisplaysAndPeripheralsPanel.svelte')).default;

const {
  CONTROL_DEPENDENT_KEYS,
  EMPTY_GRANT,
  GRANT_KEYS,
  SENSITIVE_GRANT_KEYS,
  VIEW_ONLY_OPTION_KEYS,
  canToggleGrantField,
  checkStatePill,
  deviceDisplayName,
  diffGrants,
  grantAllowedForDevice,
  hasAnyGrant,
  normalizeGrant,
  requiresGrantConfirmation,
  setGrantField,
  summarizeChecks,
} = workstations;

test('grant schema includes all 17 required boolean fields', () => {
  assert.deepEqual([...GRANT_KEYS], [
    'view',
    'control',
    'wan',
    'terminal',
    'clipboard_read',
    'clipboard_write',
    'files_read',
    'files_write',
    'playback',
    'microphone',
    'webcam',
    'printer',
    'usb',
    'tablet',
    'security_key',
    'notifications',
    'require_approval',
  ]);
  assert.equal(Object.keys(EMPTY_GRANT).length, 17);
  for (const key of GRANT_KEYS) {
    assert.equal(EMPTY_GRANT[key], false);
  }
});

test('normalizeGrant enforces view -> control -> optional rights dependencies', () => {
  // Without view, everything must clear.
  const withoutView = normalizeGrant({
    view: false,
    control: true,
    wan: true,
    require_approval: true,
    terminal: true,
    clipboard_read: true,
    playback: true,
  });
  assert.deepEqual(withoutView, EMPTY_GRANT);

  // View-only permits wan and require_approval, but clears control-dependent rights.
  const viewOnly = normalizeGrant({
    view: true,
    control: false,
    wan: true,
    require_approval: true,
    terminal: true,
    clipboard_read: true,
    files_write: true,
    usb: true,
  });
  assert.equal(viewOnly.view, true);
  assert.equal(viewOnly.control, false);
  assert.equal(viewOnly.wan, true);
  assert.equal(viewOnly.require_approval, true);
  for (const key of CONTROL_DEPENDENT_KEYS) {
    assert.equal(viewOnly[key], false, `${key} must be false in view-only mode`);
  }

  // Full control keeps all 16 booleans.
  const full = normalizeGrant(Object.fromEntries(GRANT_KEYS.map((key) => [key, true])));
  for (const key of GRANT_KEYS) {
    assert.equal(full[key], true);
  }
});

test('setGrantField requires explicit prerequisites and cascades revocations', () => {
  // Cannot enable control, wan, require_approval, or terminal without view.
  for (const key of ['control', ...VIEW_ONLY_OPTION_KEYS, ...CONTROL_DEPENDENT_KEYS]) {
    assert.deepEqual(setGrantField(EMPTY_GRANT, key, true), EMPTY_GRANT, `${key} needs prerequisites`);
  }

  // Enable view, then view-only options work while control-dependent rights remain blocked.
  let grant = setGrantField(EMPTY_GRANT, 'view', true);
  grant = setGrantField(grant, 'wan', true);
  grant = setGrantField(grant, 'require_approval', true);
  assert.equal(grant.view, true);
  assert.equal(grant.wan, true);
  assert.equal(grant.require_approval, true);
  assert.equal(setGrantField(grant, 'terminal', true).terminal, false);
  assert.equal(setGrantField(grant, 'playback', true).playback, false);

  // Enable control, then data/peripheral/terminal rights can be granted.
  grant = setGrantField(grant, 'control', true);
  grant = setGrantField(grant, 'terminal', true);
  grant = setGrantField(grant, 'clipboard_read', true);
  grant = setGrantField(grant, 'usb', true);
  assert.equal(grant.control, true);
  assert.equal(grant.terminal, true);
  assert.equal(grant.clipboard_read, true);
  assert.equal(grant.usb, true);

  // Revoking control clears control-dependent rights but keeps view, wan and require_approval.
  const afterControlRevoke = setGrantField(grant, 'control', false);
  assert.equal(afterControlRevoke.view, true);
  assert.equal(afterControlRevoke.wan, true);
  assert.equal(afterControlRevoke.require_approval, true);
  assert.equal(afterControlRevoke.control, false);
  for (const key of CONTROL_DEPENDENT_KEYS) {
    assert.equal(afterControlRevoke[key], false);
  }

  // Revoking view clears everything including wan and require_approval.
  const afterViewRevoke = setGrantField(grant, 'view', false);
  assert.deepEqual(afterViewRevoke, EMPTY_GRANT);
  assert.equal(hasAnyGrant(afterViewRevoke), false);
});

test('disabled devices cannot acquire rights but can revoke existing saved rights', () => {
  for (const key of GRANT_KEYS) {
    assert.equal(canToggleGrantField(false, EMPTY_GRANT, EMPTY_GRANT, key), false);
  }
  assert.equal(grantAllowedForDevice(false, EMPTY_GRANT, { ...EMPTY_GRANT, view: true }), false);

  const saved = normalizeGrant({ view: true, control: true, playback: true });
  // Cannot acquire new rights while disabled.
  assert.equal(canToggleGrantField(false, saved, saved, 'wan'), false);
  assert.equal(canToggleGrantField(false, saved, saved, 'terminal'), false);
  assert.equal(grantAllowedForDevice(false, saved, { ...saved, wan: true }), false);

  // Can revoke existing saved rights while disabled.
  assert.equal(canToggleGrantField(false, saved, saved, 'playback'), true);
  assert.equal(canToggleGrantField(false, saved, saved, 'control'), true);
  assert.equal(canToggleGrantField(false, saved, saved, 'view'), true);
  assert.equal(grantAllowedForDevice(false, saved, EMPTY_GRANT), true);
  assert.equal(grantAllowedForDevice(false, saved, normalizeGrant({ view: true })), true);
});

test('diffGrants and confirmation detection flag newly added sensitive and internet rights', () => {
  const baseControl = normalizeGrant({ view: true, control: true, require_approval: true });
  const basicDiff = diffGrants(EMPTY_GRANT, baseControl);
  assert.deepEqual(basicDiff.added, ['view', 'control']);
  assert.equal(basicDiff.approval, 'required');
  assert.deepEqual(basicDiff.removed, []);
  assert.equal(requiresGrantConfirmation(basicDiff), false);

  // Every sensitive/cross-internet right triggers confirmation when newly granted.
  for (const key of SENSITIVE_GRANT_KEYS) {
    const next = normalizeGrant({ ...baseControl, [key]: true });
    const diff = diffGrants(baseControl, next);
    assert.equal(requiresGrantConfirmation(diff), true, `${key} should require confirmation`);
    assert.ok(diff.sensitiveAdded.includes(key));
  }

  // Keeping an already-saved sensitive right while toggling playback does not re-trigger confirmation.
  const savedWithWan = normalizeGrant({ view: true, control: true, wan: true });
  const withPlayback = normalizeGrant({ view: true, control: true, wan: true, playback: true });
  assert.equal(requiresGrantConfirmation(diffGrants(savedWithWan, withPlayback)), false);

  // Revoking view cascades all removals into diff.removed without requiring sensitive confirmation.
  const revokeAllDiff = diffGrants(savedWithWan, EMPTY_GRANT);
  assert.deepEqual(revokeAllDiff.added, []);
  assert.deepEqual(revokeAllDiff.removed, ['view', 'control', 'wan']);
  assert.equal(requiresGrantConfirmation(revokeAllDiff), false);
});

test('removing approval grants unattended access and needs confirmation unless View is revoked', () => {
  const saved = normalizeGrant({ view: true, require_approval: true });
  const draft = normalizeGrant({ view: true });
  const diff = diffGrants(saved, draft);
  assert.equal(diff.approval, 'unattended');
  assert.deepEqual(diff.removed, []);
  assert.equal(requiresGrantConfirmation(diff), true);
  assert.equal(requiresGrantConfirmation(diffGrants(EMPTY_GRANT, draft)), true);
  assert.equal(requiresGrantConfirmation(diffGrants(saved, EMPTY_GRANT)), false);
  assert.equal(canToggleGrantField(false, saved, saved, 'require_approval'), false);
  assert.equal(grantAllowedForDevice(false, saved, draft), false);
  const { body } = render(DeviceGrantCard, { props: {
    device: { id: 'opaque', enabled: true, name: 'Laptop', grant: saved },
    draft, open: true, ontoggleopen() {}, ondraftchange() {}, onreset() {}, onsave() {},
  } });
  assert.match(body, /Confirmation required/);
  assert.match(body, /connect without approval/);
  assert.doesNotMatch(body, /Revoking/);
});

test('workstations API sends authenticated JSON payloads, accepts access-only POST replies and never replays 409', async (t) => {
  const fetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = fetch; setCsrfToken(''); });
  setCsrfToken('');
  const requests = [];
  const fakeFetch = async (input, init = {}) => {
    const url = String(input);
    const method = init.method ?? 'GET';
    const headers = init.headers ?? {};
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : undefined;
    requests.push({ url, method, credentials: init.credentials, headers, body });

    if (url === '/api/csrf-token') {
      return new Response(JSON.stringify({ csrf_token: 'csrf-1' }), { status: 200 });
    }
    if (url === '/api/workstations' && method === 'GET') {
      return new Response(
        JSON.stringify({
          enabled: false,
          background_mode: 'workstation',
          checks: [
            { id: 'os', state: 'pass', title: 'Windows edition', detail: 'Windows 11 Pro detected.' },
            { id: 'audio', state: 'blocked', title: 'Audio isolation', detail: 'Dedicated virtual route not verified.' },
          ],
          access: {
            revision: 4,
            profile: 'balanced',
            devices: [
              { id: 'a'.repeat(64), name: 'Work Laptop', enabled: true, grant: { ...EMPTY_GRANT } },
            ],
          },
        }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (url === '/api/workstations' && method === 'POST') {
      if (body.expected_revision === 99) {
        return new Response(JSON.stringify({ error: 'Revision conflict: settings changed elsewhere.' }), {
          status: 409,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (body.op === 'grant') {
        return new Response(
          JSON.stringify({
            revision: 5,
            profile: 'balanced',
            devices: [{ id: body.id, name: 'Work Laptop', enabled: true, grant: body.grant }],
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (body.op === 'profile') {
        return new Response(
          JSON.stringify({
            revision: 6,
            profile: body.profile,
            devices: [{ id: 'a'.repeat(64), name: 'Work Laptop', enabled: true, grant: { ...EMPTY_GRANT } }],
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
      if (body.op === 'revoke_all') {
        return new Response(
          JSON.stringify({
            revision: 7,
            profile: 'protect_local_gaming',
            devices: [{ id: 'a'.repeat(64), name: 'Work Laptop', enabled: true, grant: { ...EMPTY_GRANT } }],
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        );
      }
    }
    return new Response('unexpected', { status: 500 });
  };

  globalThis.fetch = fakeFetch;
  const client = api.workstations;

  const initial = await client.status();
  assert.equal(initial.enabled, false);
  assert.equal(initial.background_mode, 'workstation');
  assert.equal(initial.checks.length, 2);
  assert.equal(initial.access.revision, 4);
  assert.equal(requests[0].credentials, 'same-origin');

  const granted = await client.saveGrant(4, 'a'.repeat(64), { ...EMPTY_GRANT, view: true, wan: true });
  assert.equal(granted.revision, 5);
  assert.equal(granted.devices[0].grant.view, true);
  assert.equal(granted.devices[0].grant.wan, true);
  const grantReq = requests.find((r) => r.method === 'POST' && r.body?.op === 'grant');
  assert.equal(grantReq.headers['X-CSRF-Token'], 'csrf-1');
  assert.equal(grantReq.headers['Content-Type'], 'application/json');
  assert.equal(grantReq.body.expected_revision, 4);
  assert.equal(Object.keys(grantReq.body.grant).length, 17);

  const profiled = await client.saveProfile(5, 'protect_local_gaming');
  assert.equal(profiled.revision, 6);
  assert.equal(profiled.profile, 'protect_local_gaming');

  const revoked = await client.revokeAll(6);
  assert.equal(revoked.revision, 7);
  assert.deepEqual(revoked.devices[0].grant, EMPTY_GRANT);

  const beforeConflict = requests.length;
  await assert.rejects(
    client.saveProfile(99, 'workstation_priority'),
    (error) => error instanceof ApiError && error.status === 409,
  );
  // Exactly one POST sent; zero auto-replay on 409.
  assert.equal(requests.length, beforeConflict + 1);
});

test('workstations API retries once on stale CSRF 400 and expired session 401', async (t) => {
  const fetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = fetch; setCsrfToken(''); });
  setCsrfToken('');
  let csrfCalls = 0;
  let refreshCalls = 0;
  let postAttempts = 0;

  const fakeFetch = async (input, init = {}) => {
    const url = String(input);
    const headers = init.headers ?? {};
    if (url === '/api/csrf-token') {
      csrfCalls += 1;
      return new Response(JSON.stringify({ csrf_token: `csrf-${csrfCalls}` }), { status: 200 });
    }
    if (url === '/api/auth/refresh') {
      refreshCalls += 1;
      return new Response(JSON.stringify({ csrf_token: 'csrf-refreshed' }), { status: 200 });
    }
    if (url === '/api/workstations' && init.method === 'POST') {
      postAttempts += 1;
      if (postAttempts === 1) {
        return new Response('CSRF token required', { status: 400 });
      }
      if (postAttempts === 2) {
        assert.equal(headers['X-CSRF-Token'], 'csrf-2');
        return new Response(JSON.stringify({ revision: 2, profile: 'balanced', devices: [] }), { status: 200 });
      }
      if (postAttempts === 3) {
        return new Response('Unauthorized', { status: 401 });
      }
      assert.equal(headers['X-CSRF-Token'], 'csrf-refreshed');
      return new Response(JSON.stringify({ revision: 3, profile: 'workstation_priority', devices: [] }), { status: 200 });
    }
    return new Response('unexpected', { status: 500 });
  };

  globalThis.fetch = fakeFetch;
  const client = api.workstations;
  const first = await client.saveProfile(1, 'balanced');
  assert.equal(first.revision, 2);
  assert.equal(csrfCalls, 2);

  const second = await client.saveProfile(2, 'workstation_priority');
  assert.equal(second.revision, 3);
  assert.equal(refreshCalls, 1);
  assert.equal(postAttempts, 4);
});

test('Workstations makes no availability claims or session offers while loading', () => {
  const { body } = render(WorkstationsPage);
  assert.match(body, /<h1[^>]*>Workstations<\/h1>/);
  assert.match(body, /prepare device access/);
  assert.doesNotMatch(body, /Work streaming is unavailable/);
  assert.doesNotMatch(body, />\s*Start\s*</i);
  assert.doesNotMatch(body, /data-status="streaming"/);
  assert.doesNotMatch(body, /data-status="busy"/);
});

test('Background games explain a blocked launch and show the saved helper choice only when explicit', () => {
  const panel = (mode, enabled = false) => {
    const status = workstations.normalizeStatus({
      enabled,
      background_mode: mode,
      access: { revision: 1, profile: 'balanced', devices: [] },
    });
    return render(BackgroundGames, { props: { enabled: status.enabled, mode: status.background_mode } }).body;
  };
  const blocked = panel('workstation');
  assert.match(blocked, /unavailable in this build/);
  assert.match(blocked, /separate game audio and controllers/);
  assert.match(blocked, /select Co-op helper and save/);
  assert.match(blocked, /href="[^"]*background_mode"/);
  assert.doesNotMatch(blocked, /You selected Co-op helper/);
  const ready = panel('workstation', true);
  assert.match(ready, /isolated Windows session/);
  assert.doesNotMatch(ready, /unavailable in this build|select Co-op helper and save/);
  const selected = panel('coop_helper');
  assert.match(selected, /You selected Co-op helper/);
  assert.doesNotMatch(selected, /unavailable in this build|select Co-op helper and save/);
  assert.match(panel('invalid'), /Choose a valid mode/);
  for (const mode of [undefined, 'auto', 'nucleus', 'unrecognized']) {
    assert.doesNotMatch(panel(mode), /Background game mode|You selected Co-op helper/);
  }
});

test('ReadinessPanel renders host guidance, non-pulsing pills and hides raw check ids', () => {
  const checks = [
    { id: 'internal-check-id-999', state: 'pass', title: 'Windows edition', detail: 'Windows 11 Pro detected.' },
    { id: 'internal-audio-route-888', state: 'blocked', title: 'Audio isolation', detail: 'Dedicated virtual route not verified.' },
    { id: 'internal-input-777', state: 'pending', title: 'Input boundary', detail: 'Awaiting isolated proof run.' },
    { id: 'internal-lock-666', state: 'unknown', title: 'Lock policy', detail: 'Status could not be determined.' },
  ];
  assert.deepEqual(summarizeChecks(checks), { total: 4, pass: 1, blocked: 1, pending: 1, unknown: 1 });
  for (const check of checks) {
    const pill = checkStatePill(check.state);
    assert.notEqual(pill, 'streaming');
    assert.notEqual(pill, 'busy');
  }

  const { body } = render(ReadinessPanel, { props: { checks } });
  assert.match(body, /Windows edition/);
  assert.match(body, /Work streaming is unavailable/);
  assert.match(body, /Keep your Windows and firewall settings as they are/);
  const [lead, more] = body.split('<details');
  assert.match(lead, /Audio isolation/);
  assert.match(lead, /Dedicated virtual route not verified\./);
  assert.match(lead, /Blocked/);
  assert.doesNotMatch(lead, /Windows edition|Input boundary|Lock policy/);
  assert.match(more, /Other PC checks/);
  assert.match(more, /1 unknown · 1 pending · 1 passed/);
  assert.doesNotMatch(more, /Audio isolation|1 blocked/);
  assert.doesNotMatch(body, /<details[^>]* open/);
  assert.match(body, /Dedicated virtual route not verified\./);
  assert.match(body, /Passed/);
  assert.match(body, /Blocked/);
  assert.match(body, /Pending/);
  assert.match(body, /Unknown/);
  assert.doesNotMatch(body, /internal-check-id-999/);
  assert.doesNotMatch(body, /internal-audio-route-888/);
  assert.doesNotMatch(body, /data-status="streaming"/);
  assert.doesNotMatch(body, /data-status="busy"/);
});

test('Work shows the first applicable remedy once, ahead of the optional checks', () => {
  const report = (checks, options) => render(ReadinessPanel, { props: { checks, ...options } }).body;
  const audio = { id: 'audio', state: 'blocked', title: 'Audio', detail: 'Windows is switching devices.' };
  const encoder = { id: 'encoder', state: 'blocked', title: 'Encoding', detail: 'Check the GPU driver.' };
  const signIn = { id: 'console', state: 'blocked', title: 'Local sign-in', detail: 'Sign in at the PC.' };
  const [lead, more] = report([audio, encoder, signIn]).split('<details');
  assert.match(lead, /Sign in at the PC\./);
  assert.doesNotMatch(lead, /setting=encoder|GPU driver/);
  assert.match(more, /2 blocked/);
  assert.match(more, /setting=encoder/);
  assert.doesNotMatch(more, /Sign in at the PC\./);
  const [encoding, rest] = report([audio, encoder], { enabled: true }).split('<details');
  assert.match(encoding, /Review this PC’s checks/);
  assert.match(encoding, /Check the GPU driver\./);
  assert.match(encoding, /setting=encoder/);
  assert.doesNotMatch(rest, /setting=encoder|GPU driver/);
  const [stale] = report([audio, encoder], { enabled: true, stale: true }).split('<details');
  assert.doesNotMatch(stale, /setting=encoder|GPU driver|Review Work access/);
  const unknown = { ...encoder, state: 'unknown', detail: 'Check again after startup.' };
  const pending = { ...audio, state: 'pending', detail: 'Routing needs verification.' };
  assert.match(report([pending, unknown]).split('<details')[0], /Check again after startup\./);
  const only = report([pending], { enabled: true });
  assert.match(only, /Pending/);
  assert.match(only, /Routing needs verification\./);
  assert.doesNotMatch(only, /Review Work access|<details/);
});

test('a passing inventory cannot enable Work and stale details cannot report readiness', () => {
  const checks = [{ id: 'encoder', state: 'pass', title: 'Hardware encoding', detail: 'Probe passed.' }];
  const panel = (props) => render(ReadinessPanel, { props: { checks, ...props } }).body;
  assert.match(panel({ enabled: false }), /Work streaming is unavailable/);
  assert.match(panel({ enabled: true }), /Review Work access/);
  assert.match(panel({ enabled: true, checks: [] }), /Review this PC’s checks/);
  const stale = panel({ enabled: true, stale: true });
  assert.match(stale, /Work status is out of date/);
  assert.match(stale, /Last known PC checks/);
  assert.doesNotMatch(stale, /Review Work access|Work streaming is unavailable/);
  assert.match(stale, /href="\/"/);
  const blocked = panel({ checks: [{ ...checks[0], state: 'blocked' }] });
  assert.match(blocked, /href="[^"]*setting=encoder"/);
});

test('ProfilePanel renders all three profiles as future preferences', () => {
  const { body } = render(ProfilePanel, {
    props: {
      saved: 'balanced',
      draft: 'protect_local_gaming',
      onsave: () => {},
      onreset: () => {},
    },
  });
  assert.match(body, /Balanced/);
  assert.match(body, /Protect local gaming/);
  assert.match(body, /Workstation priority/);
  assert.match(body, /Unsaved change/);
  assert.match(body, /Save preference/);
});

test('DeviceGrantCard hides raw device ids, shows changes review and locks disabled devices', () => {
  const enabledDevice = {
    id: 'raw-opaque-device-uuid-1234',
    name: 'Studio Laptop',
    enabled: true,
    grant: normalizeGrant({ view: true }),
  };
  const draft = normalizeGrant({ view: true, control: true, wan: true, terminal: true });

  const locked = render(DeviceGrantCard, {
    props: { device: enabledDevice, draft, disabled: true, primary: true },
  }).body;
  assert.match(locked, /Review access/);
  assert.doesNotMatch(locked, /Edit access|button primary/);

  const openHtml = render(DeviceGrantCard, {
    props: {
      device: enabledDevice,
      draft,
      open: true,
      ontoggleopen: () => {},
      ondraftchange: () => {},
      onreset: () => {},
      onsave: () => {},
    },
  }).body;

  assert.match(openHtml, /Studio Laptop/);
  assert.match(openHtml, /No local approval/);
  assert.doesNotMatch(openHtml, /raw-opaque-device-uuid-1234/);
  assert.match(openHtml, /Changes review/);
  assert.match(openHtml, /Confirmation required/);
  assert.match(openHtml, /Integrated terminal/);
  assert.match(openHtml, /Allow over the internet/);
  assert.match(openHtml, /Save access/);

  const disabledDevice = {
    id: 'raw-disabled-uuid-5678',
    name: '',
    enabled: false,
    grant: { ...EMPTY_GRANT },
  };
  assert.equal(deviceDisplayName(disabledDevice.name), 'Unnamed device');
  const disabledHtml = render(DeviceGrantCard, {
    props: {
      device: disabledDevice,
      draft: { ...EMPTY_GRANT },
      open: true,
      ontoggleopen: () => {},
      ondraftchange: () => {},
      onreset: () => {},
      onsave: () => {},
    },
  }).body;

  assert.match(disabledHtml, /Unnamed device/);
  assert.doesNotMatch(disabledHtml, /raw-disabled-uuid-5678/);
  assert.match(disabledHtml, /Device is disabled/);
  assert.match(disabledHtml, /cannot acquire workstation rights/);

  // View-only device can use internet access and local approval while control-dependent groups explain the prerequisite.
  const viewOnlyHtml = render(DeviceGrantCard, {
    props: {
      device: {
        id: 'view-only-id-777',
        name: 'Conference Display',
        enabled: true,
        grant: normalizeGrant({ view: true, wan: true, require_approval: true }),
      },
      draft: normalizeGrant({ view: true, wan: true, require_approval: true }),
      open: true,
      ontoggleopen: () => {},
      ondraftchange: () => {},
      onreset: () => {},
      onsave: () => {},
    },
  }).body;
  assert.match(viewOnlyHtml, /Conference Display/);
  assert.doesNotMatch(viewOnlyHtml, /view-only-id-777/);
  assert.match(viewOnlyHtml, /View only/);
  assert.match(viewOnlyHtml, /Internet/);
  assert.match(viewOnlyHtml, /Approval required/);
  assert.match(viewOnlyHtml, /Internet access allowed\. No data, peripheral or terminal access\./);
  assert.doesNotMatch(viewOnlyHtml, /No local approval/);
  assert.match(viewOnlyHtml, /Control workstation is required to share files/);
  assert.doesNotMatch(viewOnlyHtml, /Read clipboard|Integrated terminal|Microphone/);
  assert.match(openHtml, /<details[^>]*>\s*<summary[^>]*>Data and notifications/);
});

test('malformed settings cannot be used to replace saved permissions', () => {
  const grant = { ...EMPTY_GRANT };
  const entry = { id: 'a'.repeat(64), name: 'Tablet', enabled: true, grant };
  const valid = { revision: 1, profile: 'balanced', devices: [entry] };
  assert.deepEqual(workstations.normalizeAccess(valid), valid);
  for (const patch of [
    { revision: undefined }, { revision: 1.5 }, { revision: 2 ** 53 }, { profile: 'mystery' },
    { devices: [entry, entry] }, { devices: [{ ...entry, enabled: 'false' }] },
    { devices: [{ ...entry, grant: { ...grant, view: 'false' } }] },
    { devices: [{ ...entry, grant: { ...grant, control: true } }] }
  ]) assert.throws(() => workstations.normalizeAccess({ ...valid, ...patch }));
});

test('workstation activity stays optional for old hosts and updates from GET and POST access replies', async (t) => {
  const fetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = fetch; setCsrfToken(''); });
  setCsrfToken('');

  const id = 'b'.repeat(64);
  const olderAccess = {
    revision: 1,
    profile: 'balanced',
    devices: [{ id, name: 'Studio Laptop', enabled: true, grant: { ...EMPTY_GRANT } }],
  };
  const normalizedOlder = workstations.normalizeAccess(olderAccess);
  assert.equal('activity' in normalizedOlder, false);
  assert.equal(render(ActivityPanel, { props: { activity: normalizedOlder.activity } }).body.replace(/<!--[\s\S]*?-->/g, '').trim(), '');

  globalThis.fetch = async (input, init = {}) => {
    const url = String(input);
    const method = init.method ?? 'GET';
    if (url === '/api/csrf-token') {
      return new Response(JSON.stringify({ csrf_token: 'csrf-act' }), { status: 200 });
    }
    if (url === '/api/workstations' && method === 'GET') {
      return new Response(
        JSON.stringify({
          enabled: false,
          checks: [],
          access: {
            ...olderAccess,
            activity: [
              {
                at_ms: 1734360005000,
                kind: 'access_saved',
                path: null,
                device: 'Nucleus Co-op Laptop',
                device_id: id,
                extra_field: 'hidden-extra',
              },
            ],
          },
        }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (url === '/api/workstations' && method === 'POST') {
      return new Response(
        JSON.stringify({
          revision: 2,
          profile: 'balanced',
          devices: [{ id, name: 'Studio Laptop', enabled: true, grant: { ...EMPTY_GRANT } }],
          activity: [
            { at_ms: 1734360010000, kind: 'revoked_all', path: null, device: 'Should Not Leak' },
            { at_ms: 1734360005000, kind: 'access_saved', path: 'secret_path', device: 'Studio Laptop' },
          ],
        }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    return new Response('unexpected', { status: 500 });
  };

  const initial = await api.workstations.status();
  assert.deepEqual(initial.access.activity, [
    { at_ms: 1734360005000, kind: 'access_saved', path: null, device: 'The co-op helper Laptop' },
  ]);

  const updated = await api.workstations.revokeAll(1);
  assert.deepEqual(updated.activity, [
    { at_ms: 1734360010000, kind: 'revoked_all', path: null, device: null },
    { at_ms: 1734360005000, kind: 'access_saved', path: null, device: 'Studio Laptop' },
  ]);

  // Bounded at 32 items in host order.
  const many = Array.from({ length: 40 }, (_, index) => ({
    at_ms: 1734360000000 - index * 1000,
    kind: 'started',
    path: 'lan',
    device: `Device ${index}`,
  }));
  const capped = workstations.normalizeActivity(many);
  assert.equal(capped.length, 32);
  assert.equal(capped[0].device, 'Device 0');
  assert.equal(capped[31].device, 'Device 31');
});

test('ActivityPanel renders truthful empty state, all event variants, paths and bounded preview', () => {
  const emptyHtml = render(ActivityPanel, { props: { activity: [] } }).body;
  assert.match(emptyHtml, /Recent activity/);
  assert.match(emptyHtml, /No events/);
  assert.match(emptyHtml, /No workstation activity since Rubylight started\./);
  assert.doesNotMatch(emptyHtml, /<ol\b/);

  const baseMs = Date.UTC(2026, 11, 16, 14, 30, 0);
  const allEvents = [
    { at_ms: baseMs + 10_000, kind: 'started', path: 'lan', device: 'Desk Laptop' },
    { at_ms: baseMs + 9_000, kind: 'resumed', path: 'wan', device: 'Travel Tablet' },
    { at_ms: baseMs + 8_000, kind: 'handoff', path: 'lan', device: 'Studio Desktop' },
    { at_ms: baseMs + 7_000, kind: 'viewer_joined', path: 'wan', device: 'Meeting Display' },
    { at_ms: baseMs + 6_000, kind: 'declined', path: 'lan', device: 'Guest Laptop' },
    { at_ms: baseMs + 5_000, kind: 'cancelled', path: 'wan', device: 'Field Laptop' },
    { at_ms: baseMs + 4_000, kind: 'expired', path: 'lan', device: 'Remote Phone' },
    { at_ms: baseMs + 3_000, kind: 'failed', path: 'wan', device: 'Blocked Tablet' },
    { at_ms: baseMs + 2_000, kind: 'access_saved', path: null, device: 'Office Laptop' },
    { at_ms: baseMs + 1_000, kind: 'revoked', path: null, device: 'Old Laptop' },
    { at_ms: baseMs, kind: 'revoked_all', path: null, device: null },
  ];

  // Bounded preview shows the first 6 events and lets the user expand the rest.
  const previewHtml = render(ActivityPanel, { props: { activity: allEvents } }).body;
  assert.match(previewHtml, /11 events/);
  assert.match(previewHtml, /Showing 6 of 11 events\./);
  assert.match(previewHtml, /Show all 11 events/);
  assert.ok(previewHtml.indexOf('Show all 11 events') < previewHtml.indexOf('<ol'),
    'the disclosure control stays above the list as it expands');
  assert.match(previewHtml, /aria-expanded="false"/);
  assert.match(previewHtml, /Desk Laptop/);
  assert.match(previewHtml, /Field Laptop/);
  assert.doesNotMatch(previewHtml, /Remote Phone/);
  assert.doesNotMatch(previewHtml, /All access revoked/);

  // Expanded view renders every variant with scoped copy, path labels, safe local time and no pulsing badges.
  const expandedHtml = render(ActivityPanel, { props: { activity: allEvents, expanded: true } }).body;
  assert.match(expandedHtml, /Show fewer/);
  assert.match(expandedHtml, /aria-expanded="true"/);
  for (const label of [
    'Started',
    'Resumed',
    'Controller handoff',
    'Viewer joined',
    'Declined',
    'Cancelled',
    'Expired',
    'Failed',
    'Access saved',
    'Access revoked',
    'All access revoked',
    'Local network',
    'Internet',
  ]) {
    assert.ok(expandedHtml.includes(label), `expected ${label}`);
  }
  assert.match(expandedHtml, /declined the request or could not confirm approval/i);
  assert.match(expandedHtml, /cancelled or interrupted/i);
  assert.match(expandedHtml, /timed out before the connection was ready/i);
  assert.match(expandedHtml, /could not connect to the workstation/i);
  assert.match(expandedHtml, /<time[^>]*datetime="2026-12-16T14:30:10\.000Z"/);
  assert.equal(expandedHtml.includes(String(baseMs + 10_000)), false);
  assert.doesNotMatch(expandedHtml, /Former device/);
  assert.doesNotMatch(expandedHtml, /badge live/);
  assert.doesNotMatch(expandedHtml, /data-status="streaming"/);
  assert.doesNotMatch(expandedHtml, /data-status="busy"/);
});

test('ActivityPanel hides unknown kinds/fields, uses Former device for null names, omits device on revoked_all and escapes labels', () => {
  const rawEvents = [
    {
      at_ms: Date.UTC(2026, 11, 16, 15, 0, 0),
      kind: 'future_secret_kind',
      path: 'internal_relay_path',
      device: 'Nucleus Co-op <script>alert("x") & 1</script>',
      id: 'raw-event-id-999',
      device_id: 'c'.repeat(64),
      reason: 'INTERNAL_SECRET_REASON',
    },
    {
      at_ms: Date.UTC(2026, 11, 16, 14, 59, 0),
      kind: 'started',
      path: 'lan',
      device: null,
      machine_name: 'WORKSTATION-HOSTNAME-01',
    },
    {
      at_ms: 0,
      kind: 'revoked_all',
      path: null,
      device: 'Should Not Render',
    },
  ];

  const { body } = render(ActivityPanel, { props: { activity: rawEvents } });
  assert.match(body, /Other activity/);
  assert.match(body, /Recorded workstation event\./);
  assert.match(body, /The co-op helper &lt;script(?:>|&gt;)alert\("x"\) &amp; 1&lt;\/script(?:>|&gt;)/);
  assert.match(body, /Former device/);
  assert.match(body, /All access revoked/);
  assert.match(body, /Time unavailable/);

  for (const forbidden of [
    'future_secret_kind',
    'internal_relay_path',
    'raw-event-id-999',
    'c'.repeat(64),
    'INTERNAL_SECRET_REASON',
    'WORKSTATION-HOSTNAME-01',
    'Should Not Render',
    'Nucleus',
    '<script>',
  ]) {
    assert.equal(body.includes(forbidden), false, `must not echo ${forbidden}`);
  }
});

test('emergency disconnect has no device or network label and preserves saved grants', () => {
  for (const emergency of ['disconnecting', 'approval_required']) {
    const status = workstations.normalizeAccess({
      revision: 1, profile: 'balanced', devices: [], emergency,
      activity: [{ at_ms: 5, kind: 'emergency_disconnect', device: 'private', path: 'lan' }],
    });
    assert.equal(status.emergency, emergency);
    assert.deepEqual(status.activity, [{ at_ms: 5, kind: 'emergency_disconnect', device: null, path: null }]);
    assert.equal(workstations.activityDeviceLabel('emergency_disconnect', 'private'), null);
  }
});

test('ProfilePanel supports Custom profile and only renders provider-supported GPU limit controls', () => {
  const withoutGpu = render(ProfilePanel, {
    props: {
      saved: 'balanced',
      draft: 'custom',
      customDraft: { cpu_percent: 60, bandwidth_mbps: 35, max_fps: 60, gpu_limit_percent: null },
      capabilities: {
        cpu_percent: { min: 15, max: 100, step: 5, default: 60 },
        bandwidth_mbps: { min: 5, max: 150, step: 5, default: 30 },
        max_fps: { min: 15, max: 120, step: 5, default: 60 },
        gpu_limit_percent: null,
        gpu_limit_supported: false,
        gpu_limit_reason: 'Provider does not expose a workstation-scoped GPU cap.',
      },
      onsave: () => {},
      onreset: () => {},
    },
  }).body;
  assert.match(withoutGpu, /Custom/);
  assert.match(withoutGpu, /CPU budget/);
  assert.match(withoutGpu, /Bandwidth ceiling/);
  assert.match(withoutGpu, /Maximum frame rate/);
  assert.match(withoutGpu, /GPU cap unavailable/);
  assert.match(withoutGpu, /global game limiters/i);
  assert.doesNotMatch(withoutGpu, /Workstation GPU budget/);

  const withGpu = render(ProfilePanel, {
    props: {
      saved: 'custom',
      draft: 'custom',
      savedCustom: { cpu_percent: 50, bandwidth_mbps: 40, max_fps: 60, gpu_limit_percent: 45 },
      customDraft: { cpu_percent: 50, bandwidth_mbps: 40, max_fps: 60, gpu_limit_percent: 45 },
      capabilities: {
        cpu_percent: { min: 15, max: 100, step: 5, default: 60 },
        bandwidth_mbps: { min: 5, max: 150, step: 5, default: 30 },
        max_fps: { min: 15, max: 120, step: 5, default: 60 },
        gpu_limit_percent: { min: 20, max: 90, step: 5, default: 50 },
        gpu_limit_supported: true,
        gpu_limit_reason: null,
      },
      onsave: () => {},
      onreset: () => {},
    },
  }).body;
  assert.match(withGpu, /Workstation GPU budget/);
  assert.doesNotMatch(withGpu, /GPU cap unavailable/);
});

test('ActiveSessionPanel renders generation, phase, controller, viewers, telemetry scopes and never offers Start', () => {
  const session = workstations.normalizeSession({
    generation: 7,
    phase: 'active',
    started_at_ms: Date.UTC(2026, 11, 17, 10, 0, 0),
    presentation: 'apps',
    presentation_label: 'VS Code and Terminal',
    controller: {
      id: 'visit-ctrl-secret-1',
      name: 'Studio Laptop',
      role: 'controller',
      path: 'lan',
      connected_at_ms: Date.UTC(2026, 11, 17, 10, 1, 0),
    },
    viewers: [
      {
        id: 'visit-view-secret-2',
        name: 'Conference Tablet',
        role: 'viewer',
        path: 'wan',
        presentation: 'single_app',
        presentation_label: 'Design Review',
      },
    ],
    affected_apps: ['Code.exe', 'Terminal'],
    telemetry: {
      cpu: { value: 24, unit: '%', scope: 'workstation session', limit: 60 },
      gpu: { value: 18, unit: '%', scope: 'workstation encoder' },
      vram: { value: 1.4, unit: 'GiB', scope: 'workstation surfaces' },
      ram: { value: 2048, unit: 'MiB', scope: 'workstation processes' },
      bandwidth: { value: 18.5, unit: 'Mbps', scope: 'workstation stream', limit: 40 },
      throttled: true,
      throttle_reason: 'Local game active on physical display',
    },
  });
  const { body } = render(ActiveSessionPanel, {
    props: {
      session,
      ondisconnectcontroller: () => {},
      onremoveviewer: () => {},
      onrevokeviewer: () => {},
      onemergencydisconnect: () => {},
      onrestart: () => {},
      onend: () => {},
    },
  });
  assert.match(body, /Generation 7/);
  assert.match(body, /Active/);
  assert.match(body, /VS Code and Terminal/);
  assert.match(body, /Studio Laptop/);
  assert.match(body, /Conference Tablet/);
  assert.match(body, /Local network/);
  assert.match(body, /Internet/);
  assert.match(body, /Remove/);
  assert.match(body, /Revoke/);
  assert.match(body, /Disconnect controller/);
  assert.match(body, /Emergency disconnect/);
  assert.match(body, /Restart workstation/);
  assert.match(body, /End workstation/);
  assert.match(body, /Scope: workstation session/);
  assert.match(body, /Scope: workstation stream/);
  assert.match(body, /Local game active on physical display/);
  assert.doesNotMatch(body, /visit-ctrl-secret-1|visit-view-secret-2/);
  assert.doesNotMatch(body, />\s*Start\s*</i);
  assert.doesNotMatch(body, /data-status="streaming"/);
});

test('IdlePolicyPanel defaults to preserve indefinitely and renders timeout and lock controls', () => {
  const preserved = render(IdlePolicyPanel, {
    props: {
      saved: workstations.DEFAULT_IDLE_POLICY,
      draft: workstations.DEFAULT_IDLE_POLICY,
      onsave: () => {},
      onreset: () => {},
    },
  }).body;
  assert.match(preserved, /Preserve indefinitely/);
  assert.match(preserved, /Disconnect on PC lock/);
  assert.doesNotMatch(preserved, /Detach idle attachments after/);

  const timeoutDraft = { mode: 'auto_detach', timeout_minutes: 45, disconnect_on_lock: true };
  const autoDetach = render(IdlePolicyPanel, {
    props: {
      saved: workstations.DEFAULT_IDLE_POLICY,
      draft: timeoutDraft,
      onsave: () => {},
      onreset: () => {},
    },
  }).body;
  assert.match(autoDetach, /Detach idle attachments after \(minutes\)/);
  assert.match(autoDetach, /Auto-detach after 45 min · Disconnect on lock/);
  assert.match(autoDetach, /Save idle policy/);
});

test('ProcessesPanel renders workstation-scoped PID + start time and enforces verified termination payload', async (t) => {
  const processes = workstations.normalizeProcesses([
    { pid: 4120, start_time_ms: 1734400001000, name: 'code.exe', title: 'Rubylight — VS Code', cpu_percent: 4.2, memory_mib: 612 },
    { pid: 4001, start_time_ms: 1734400000000, name: 'workstation-worker.exe', protected: true },
    // Missing start_time_ms must be dropped so unverified PIDs can never be rendered/terminated.
    { pid: 9999, name: 'unverified.exe' },
  ]);
  assert.equal(processes.length, 2);
  const { body } = render(ProcessesPanel, {
    props: {
      processes,
      generation: 3,
      onterminate: () => {},
    },
  });
  assert.match(body, /code\.exe/);
  assert.match(body, /4120/);
  assert.match(body, /Protected/);
  assert.doesNotMatch(body, /unverified\.exe/);

  const fetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = fetch; setCsrfToken(''); });
  setCsrfToken('csrf-proc');
  let sentBody = null;
  globalThis.fetch = async (input, init = {}) => {
    if (String(input) === '/api/workstations') {
      sentBody = JSON.parse(init.body);
      return new Response(JSON.stringify({ revision: 9, profile: 'balanced', devices: [] }), { status: 200 });
    }
    return new Response('unexpected', { status: 500 });
  };
  await assert.rejects(api.workstations.terminateProcess(8, 3, 4120, 0), /start time/);
  await api.workstations.terminateProcess(8, 3, 4120, 1734400001000);
  assert.deepEqual(sentBody, {
    op: 'terminate_process',
    expected_revision: 8,
    generation: 3,
    pid: 4120,
    start_time_ms: 1734400001000,
  });
});

test('DisplaysAndPeripheralsPanel renders display layout and per-class detach/revoke controls without leaking raw ids', () => {
  const displays = workstations.normalizeDisplays([
    { id: 'internal-slot-id-1', label: 'Work Monitor 1', width: 2560, height: 1440, refresh_hz: 60, scale_percent: 125, orientation: 'landscape', primary: true, virtual: true },
  ]);
  const peripherals = workstations.normalizePeripherals([
    { id: 'attach-mic-secret', kind: 'microphone', label: 'Headset Mic', device_name: 'Studio Laptop', active: true, direction: 'input' },
    { id: 'attach-usb-secret', kind: 'usb', label: 'Hardware Security Key', device_name: 'Studio Laptop', active: false, direction: 'bidirectional' },
  ]);
  const { body } = render(DisplaysAndPeripheralsPanel, {
    props: {
      displays,
      peripherals,
      generation: 4,
      ondetach: () => {},
      onrevoke: () => {},
    },
  });
  assert.match(body, /Work Monitor 1/);
  assert.match(body, /2560 × 1440/);
  assert.match(body, /125% scale/);
  assert.match(body, /Headset Mic/);
  assert.match(body, /Recording \/ live/);
  assert.match(body, /Hardware Security Key/);
  assert.match(body, /Detach/);
  assert.match(body, /Revoke class/);
  assert.doesNotMatch(body, /internal-slot-id-1|attach-mic-secret|attach-usb-secret/);
});

test('extractWorkstationOverview stays null for legacy hosts and parses additive live summary cleanly', () => {
  assert.equal(workstations.extractWorkstationOverview({ host_name: 'PC' }, { appRunning: false }), null);
  const summary = workstations.extractWorkstationOverview(
    {
      host_name: 'PC',
      workstation: {
        enabled: true,
        readiness: 'ready',
        phase: 'active',
        controller: 'Work Laptop',
        viewers: ['Tablet A'],
        viewer_count: 1,
        next_action: { label: 'Manage session', href: '/workstations' },
      },
    },
    null,
  );
  assert.equal(summary.enabled, true);
  assert.equal(summary.phase, 'active');
  assert.equal(summary.controller, 'Work Laptop');
  assert.deepEqual(summary.viewers, ['Tablet A']);
  assert.equal(summary.viewer_count, 1);
  assert.equal(summary.next_action.href, '/workstations');
});

test('ReadinessPanel renders optional owned repair action with elevation/restart notice', () => {
  const { body } = render(ReadinessPanel, {
    props: {
      enabled: false,
      checks: [{ id: 'audio', state: 'blocked', title: 'Audio isolation', detail: 'Needs repair.' }],
      repair: {
        id: 'restore-virtual-audio',
        label: 'Restore virtual speaker route',
        summary: 'Reverts only Rubylight-owned speaker changes.',
        requires_elevation: true,
        requires_restart: true,
      },
      onrepair: () => {},
    },
  });
  assert.match(body, /Restore virtual speaker route/);
  assert.match(body, /Requires administrator confirmation/);
  assert.match(body, /Requires a Windows restart/);
  assert.match(body, /Review repair/);
});

test('security_key grant defaults off, requires control, stays separate from usb, and renders plain-language copy', () => {
  assert.equal(EMPTY_GRANT.security_key, false);

  // Enabling USB never implicitly enables security_key.
  const usbOnly = normalizeGrant({ view: true, control: true, usb: true });
  assert.equal(usbOnly.usb, true);
  assert.equal(usbOnly.security_key, false);

  // View-only clears security_key; control permits toggling it on.
  const viewOnly = normalizeGrant({ view: true, control: false, security_key: true });
  assert.equal(viewOnly.security_key, false);
  const ctrl = setGrantField(setGrantField(EMPTY_GRANT, 'view', true), 'control', true);
  const withKey = setGrantField(ctrl, 'security_key', true);
  assert.equal(withKey.security_key, true);
  assert.equal(requiresGrantConfirmation(diffGrants(ctrl, withKey)), true);

  // Legacy 16-field host payloads (without security_key) normalize cleanly with security_key = false.
  const { security_key: _omitted, ...legacyGrant } = { ...EMPTY_GRANT, view: true, control: true, usb: true };
  const legacyAccess = workstations.normalizeAccess({
    revision: 3,
    profile: 'balanced',
    devices: [{ id: 'b'.repeat(64), name: 'Legacy Laptop', enabled: true, grant: legacyGrant }],
  });
  assert.equal(legacyAccess.devices[0].grant.security_key, false);

  // DeviceGrantCard renders plain-language "Security keys (WebAuthn)" copy without internal DVC names or Experimental.
  const { body } = render(DeviceGrantCard, {
    props: {
      device: { id: 'c'.repeat(64), name: 'Work Laptop', enabled: true, grant: ctrl },
      draft: ctrl,
      open: true,
      ontoggleopen: () => {},
      ondraftchange: () => {},
      onreset: () => {},
      onsave: () => {},
    },
  });
  assert.match(body, /Security keys \(WebAuthn\)/);
  assert.match(body, /Controller-only and separate from USB forwarding/);
  assert.doesNotMatch(body, /WebAuthN_Channel|MS-RDPEWA|webauthn\.dll|Experimental/i);
});
