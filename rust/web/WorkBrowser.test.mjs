import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location = new URL('https://workstation.local/work/');
globalThis.window = new EventTarget();

const server = await createTestServer();
const { render } = await server.ssrLoadModule('svelte/server');
const work = await server.ssrLoadModule('/src/lib/webrtc/work.ts');
const WorkPage = (await server.ssrLoadModule('/src/work/Work.svelte')).default;
const WorkAuthCard = (await server.ssrLoadModule('/src/work/WorkAuthCard.svelte')).default;
const WorkToolbar = (await server.ssrLoadModule('/src/work/WorkToolbar.svelte')).default;
const WorkAudiencePanel = (await server.ssrLoadModule('/src/work/WorkAudiencePanel.svelte')).default;
const WorkDiagnosticsCard = (await server.ssrLoadModule('/src/work/WorkDiagnosticsCard.svelte')).default;

const workDir = fileURLToPath(new URL('./src/work/', import.meta.url));
const workLibPath = fileURLToPath(new URL('./src/lib/webrtc/work.ts', import.meta.url));

test('standalone /work/ bundle strictly excludes admin console, /play/, /guest/ and stream-time blur', () => {
  const files = [
    ...readdirSync(workDir).map((name) => join(workDir, name)),
    workLibPath,
  ];
  assert.ok(files.length >= 6);
  const forbiddenImport = /from\s+['"][^'"]*(?:\/pages\/|\/play\/|\/guest\/|lib\/api|lib\/router|lib\/session|components\/Button\.svelte)/;
  const forbiddenBlur = /backdrop-filter\s*:/i;

  for (const file of files) {
    const source = readFileSync(file, 'utf8');
    assert.equal(forbiddenImport.test(source), false, `${file} must not import console, /play/, /guest/ or admin auth/router modules`);
    assert.equal(forbiddenBlur.test(source), false, `${file} must not apply stream-time backdrop-filter blur`);
    assert.equal(/document\.cookie/.test(source), false, `${file} must never read admin-console cookies`);
    assert.equal(/\/guest\b/.test(source) && /inviteToken/.test(source), false, `${file} must never accept /guest invite links`);
  }
});

test('authorizeWorkSession posts to /work/auth with credentials: omit and rejects expired grants', async () => {
  const requests = [];
  const fakeFetch = async (url, init) => {
    requests.push({ url: String(url), init });
    return new Response(
      JSON.stringify({
        grant_token: 'work-grant-opaque-1',
        expires_at_ms: Date.now() + 300_000,
        host_name: 'Office PC',
        generation: 5,
        role: 'controller',
        device_name: 'Work Laptop Browser',
        path: 'lan',
        permissions: {
          control: true,
          clipboard_read: true,
          clipboard_write: false,
          files_read: true,
          files_write: true,
          playback: true,
          microphone: false,
          handoff: true,
          manage_audience: true,
          restart_workstation: true,
          end_workstation: true,
        },
        displays: [{ id: 'd1', label: 'Primary Work', width: 2560, height: 1440, primary: true }],
        presentations: [{ id: 'p1', kind: 'desktop', label: 'Full workstation desktop' }],
        affected_apps: ['VS Code', 'Terminal'],
      }),
      { status: 200, headers: { 'Content-Type': 'application/json' } },
    );
  };

  const grant = await work.authorizeWorkSession(
    { code: 'ABCD-1234', deviceName: 'Work Laptop Browser', requestedRole: 'controller' },
    fakeFetch,
  );
  assert.equal(requests.length, 1);
  assert.equal(requests[0].url, '/work/auth');
  assert.equal(requests[0].init.method, 'POST');
  assert.equal(requests[0].init.credentials, 'omit');
  assert.equal(grant.hostName, 'Office PC');
  assert.equal(grant.generation, 5);
  assert.equal(grant.role, 'controller');
  assert.equal(work.isGrantExpired(grant), false);
  assert.deepEqual(grant.affectedApps, ['VS Code', 'Terminal']);

  // Expired grants must be rejected at parse time.
  assert.throws(
    () =>
      work.normalizeWorkAuthGrant({
        grant_token: 'expired-token',
        expires_at_ms: Date.now() - 1000,
        generation: 5,
        role: 'controller',
      }),
    /expired/i,
  );

  assert.equal(work.workSignalUrl({ protocol: 'https:', host: 'pc.local:47991' }), 'wss://pc.local:47991/work/signal');
  assert.equal(work.workSignalUrl({ protocol: 'http:', host: 'pc.local:47991' }), 'ws://pc.local:47991/work/signal');
});

test('effectiveWorkCapabilities requires BOTH host grant AND browser support and clamps view-only roles', () => {
  const allHostPerms = {
    control: true,
    clipboardRead: true,
    clipboardWrite: true,
    filesRead: true,
    filesWrite: true,
    playback: true,
    microphone: true,
    handoff: true,
    manageAudience: true,
    restartWorkstation: true,
    endWorkstation: true,
  };
  const partialBrowser = {
    secureContext: false,
    clipboardRead: false,
    clipboardWrite: false,
    filePicker: true,
    audioOutput: true,
    microphone: false,
    fullscreen: true,
    pointerLock: true,
  };

  const controllerCaps = work.effectiveWorkCapabilities('controller', allHostPerms, partialBrowser);
  assert.equal(controllerCaps.control, true);
  assert.equal(controllerCaps.playback, true);
  assert.equal(controllerCaps.filesRead, true);
  assert.equal(controllerCaps.clipboardRead, false, 'clipboard requires browser support too');
  assert.equal(controllerCaps.clipboardWrite, false);
  assert.equal(controllerCaps.microphone, false, 'microphone requires browser support too');

  // View-only role clamps all control, clipboard, files, playback, mic, and management rights even if host object had true.
  const fullBrowser = {
    secureContext: true,
    clipboardRead: true,
    clipboardWrite: true,
    filePicker: true,
    audioOutput: true,
    microphone: true,
    fullscreen: true,
    pointerLock: true,
  };
  const viewerCaps = work.effectiveWorkCapabilities('viewer', allHostPerms, fullBrowser);
  assert.equal(viewerCaps.control, false);
  assert.equal(viewerCaps.clipboardRead, false);
  assert.equal(viewerCaps.clipboardWrite, false);
  assert.equal(viewerCaps.filesRead, false);
  assert.equal(viewerCaps.filesWrite, false);
  assert.equal(viewerCaps.playback, false);
  assert.equal(viewerCaps.microphone, false);
  assert.equal(viewerCaps.manageAudience, false);
  assert.equal(viewerCaps.restartWorkstation, false);
  assert.equal(viewerCaps.endWorkstation, false);
  assert.equal(viewerCaps.handoff, true, 'viewer with handoff grant may request Continue here');
});

test('isInputReleaseShortcut matches Ctrl+Alt+Shift+R and Ctrl+Alt+Shift+Z', () => {
  assert.equal(work.isInputReleaseShortcut({ ctrlKey: true, altKey: true, shiftKey: true, code: 'KeyR' }), true);
  assert.equal(work.isInputReleaseShortcut({ ctrlKey: true, altKey: true, shiftKey: true, code: 'KeyZ' }), true);
  assert.equal(work.isInputReleaseShortcut({ ctrlKey: true, altKey: false, shiftKey: true, code: 'KeyR' }), false);
  assert.equal(work.isInputReleaseShortcut({ ctrlKey: true, altKey: true, shiftKey: true, code: 'KeyA' }), false);
});

test('WorkAuthCard renders explicit workstation auth without console cookies or guest links', () => {
  const { body } = render(WorkAuthCard, {
    props: {
      phase: 'auth',
      onsubmit: () => {},
      oncancel: () => {},
      onretry: () => {},
      onthemechange: () => {},
      onopendiagnostics: () => {},
    },
  });
  assert.match(body, /Authorize browser workstation/);
  assert.match(body, /Workstation authorization code/);
  assert.match(body, /never reuse admin-console cookies or guest links/i);
  assert.match(body, /Controller/);
  assert.match(body, /View only/);
  assert.match(body, /Authorize and attach/);
});

test('WorkToolbar gates optional controls by effective capabilities and exposes release, switchers, handoff and lifecycle actions', () => {
  const baseProps = {
    hostName: 'Studio PC',
    role: 'controller',
    generation: 4,
    remainingGrantSec: 600,
    displays: [
      { id: 'd1', label: 'Primary Work', width: 2560, height: 1440, primary: true },
      { id: 'd2', label: 'Side Display', width: 1920, height: 1080, primary: false },
    ],
    presentations: [
      { id: 'p1', kind: 'desktop', label: 'Full workstation desktop' },
      { id: 'p2', kind: 'apps', label: 'Shared app windows' },
    ],
    indicators: {
      microphoneActive: true,
      recordingActive: true,
      sharingDesktop: true,
      viewerCount: 2,
      inputCaptured: true,
    },
    onreleaseinput: () => {},
    onswitchdisplay: () => {},
    onswitchpresentation: () => {},
    ontogglemute: () => {},
    ontogglemic: () => {},
    onclipboardpaste: () => {},
    onclipboardcopy: () => {},
    onfiletransfer: () => {},
    onhandoff: () => {},
    ontoggleaudience: () => {},
    ontogglediagnostics: () => {},
    ontogglefullscreen: () => {},
    ontogglepin: () => {},
    onthemechange: () => {},
    ondisconnect: () => {},
    onrestart: () => {},
    onend: () => {},
  };

  // Restricted capabilities: clipboard, files, playback, mic must NOT appear.
  const restricted = render(WorkToolbar, {
    props: {
      ...baseProps,
      capabilities: {
        control: true,
        clipboardRead: false,
        clipboardWrite: false,
        filesRead: false,
        filesWrite: false,
        playback: false,
        microphone: false,
        handoff: false,
        manageAudience: true,
        restartWorkstation: true,
        endWorkstation: true,
      },
    },
  }).body;
  assert.match(restricted, /Release input/);
  assert.match(restricted, /Ctrl\+Alt\+Shift\+R/);
  assert.match(restricted, /Primary Work/);
  assert.match(restricted, /Full workstation desktop/);
  assert.match(restricted, /Recording/);
  assert.match(restricted, /Mic live/);
  assert.match(restricted, /Sharing desktop/);
  assert.match(restricted, /2 viewers/);
  assert.match(restricted, /Disconnect/);
  assert.match(restricted, /Restart workstation/);
  assert.match(restricted, /End workstation/);
  assert.doesNotMatch(restricted, /Paste to Work|Get clipboard|Files|Stop mic|Microphone|Audio/);

  // Viewer with handoff sees Continue here and does not see controller-only actions.
  const viewerHtml = render(WorkToolbar, {
    props: {
      ...baseProps,
      role: 'viewer',
      capabilities: {
        control: false,
        clipboardRead: false,
        clipboardWrite: false,
        filesRead: false,
        filesWrite: false,
        playback: false,
        microphone: false,
        handoff: true,
        manageAudience: false,
        restartWorkstation: false,
        endWorkstation: false,
      },
    },
  }).body;
  assert.match(viewerHtml, /View only/);
  assert.match(viewerHtml, /Continue here/);
  assert.doesNotMatch(viewerHtml, /Restart workstation|End workstation/);
});

test('WorkAudiencePanel, WorkDiagnosticsCard and Work root render cleanly without taskbar emulation', () => {
  const audienceHtml = render(WorkAudiencePanel, {
    props: {
      audience: [
        { id: 'm1', name: 'Work Laptop', role: 'controller', path: 'lan' },
        { id: 'm2', name: 'Review iPad', role: 'viewer', path: 'wan', presentationLabel: 'Design Window' },
      ],
      canManage: true,
      sharingDesktop: true,
      onremove: () => {},
      onrevoke: () => {},
      onclose: () => {},
    },
  }).body;
  assert.match(audienceHtml, /Work Laptop/);
  assert.match(audienceHtml, /Review iPad/);
  assert.match(audienceHtml, /Remove/);
  assert.match(audienceHtml, /Revoke/);
  assert.match(audienceHtml, /Full workstation desktop is currently shared/);

  const diagItems = work.buildWorkDiagnostics(
    null,
    {
      secureContext: false,
      clipboardRead: false,
      clipboardWrite: false,
      filePicker: true,
      audioOutput: true,
      microphone: false,
      fullscreen: true,
      pointerLock: true,
    },
    null,
    'disconnected',
  );
  const diagHtml = render(WorkDiagnosticsCard, {
    props: {
      items: diagItems,
      onclose: () => {},
    },
  }).body;
  assert.match(diagHtml, /Workstation diagnostics/);
  assert.match(diagHtml, /Open \/work\/ over HTTPS/);
  assert.match(diagHtml, /without emulating a native taskbar/);

  const rootHtml = render(WorkPage).body;
  assert.match(rootHtml, /Authorize browser workstation/);
});

class FakeWorkSocket {
  static instances = [];
  constructor(url, protocols) {
    this.url = url;
    this.protocols = protocols;
    this.protocol = '';
    this.sent = [];
    this.closed = false;
    FakeWorkSocket.instances.push(this);
  }
  send(data) {
    this.sent.push(JSON.parse(data));
  }
  close(reason = '') {
    if (this.closed) return;
    this.closed = true;
    this.onclose?.({ reason });
  }
  open(protocol = work.WORK_PROTOCOL) {
    this.protocol = protocol;
    this.onopen?.();
  }
  receive(message) {
    this.onmessage?.({ data: JSON.stringify({ version: 2, ...message }) });
  }
}

class FakeDataChannel {
  constructor(label, options = {}) {
    this.label = label;
    this.options = options;
    this.readyState = 'open';
    this.bufferedAmount = 0;
    this.bufferedAmountLowThreshold = 0;
    this.sent = [];
    this.onmessage = null;
    this.closed = false;
  }
  send(data) {
    this.sent.push(typeof data === 'string' ? JSON.parse(data) : data);
  }
  close() {
    this.closed = true;
    this.readyState = 'closed';
  }
  deliver(payload) {
    this.onmessage?.({ data: typeof payload === 'string' ? payload : JSON.stringify(payload) });
  }
}

class FakePeerConnection {
  static instances = [];
  constructor(config) {
    this.config = config;
    this.connectionState = 'new';
    this.channels = [];
    this.remoteDescription = null;
    this.localDescription = null;
    this.closed = false;
    FakePeerConnection.instances.push(this);
  }
  createDataChannel(label, options) {
    const ch = new FakeDataChannel(label, options);
    this.channels.push(ch);
    return ch;
  }
  async setRemoteDescription(desc) {
    this.remoteDescription = desc;
  }
  async createAnswer() {
    return { type: 'answer', sdp: 'v=0\r\ns=work-answer\r\n' };
  }
  async setLocalDescription(desc) {
    this.localDescription = desc;
  }
  async addIceCandidate() {}
  async getStats() {
    return new Map();
  }
  close() {
    this.closed = true;
    this.connectionState = 'closed';
  }
}

class FakeMediaStream {
  constructor() {
    this.tracks = [];
  }
  addTrack(track) {
    this.tracks.push(track);
  }
}

async function withMockWebRtc(fn) {
  const prevWs = globalThis.WebSocket;
  const prevPc = globalThis.RTCPeerConnection;
  const prevMedia = globalThis.MediaStream;
  FakeWorkSocket.instances = [];
  FakePeerConnection.instances = [];
  globalThis.WebSocket = FakeWorkSocket;
  globalThis.RTCPeerConnection = FakePeerConnection;
  globalThis.MediaStream = FakeMediaStream;
  try {
    return await fn();
  } finally {
    globalThis.WebSocket = prevWs;
    globalThis.RTCPeerConnection = prevPc;
    globalThis.MediaStream = prevMedia;
  }
}

function makeGrant(overrides = {}) {
  const now = Date.now();
  return work.normalizeWorkAuthGrant(
    {
      grant_token: 'work-grant-token-64',
      expires_at_ms: now + 300_000,
      host_name: 'Office PC',
      generation: 5,
      role: 'controller',
      device_name: 'Browser Workstation',
      path: 'lan',
      permissions: {
        control: true,
        clipboard_read: true,
        clipboard_write: true,
        files_read: true,
        files_write: true,
        playback: true,
        microphone: false,
        handoff: true,
        manage_audience: true,
        restart_workstation: true,
        end_workstation: true,
      },
      displays: [{ id: 'd1', label: 'Primary Work', width: 1920, height: 1080, primary: true }],
      presentations: [{ id: 'apps', kind: 'apps', label: 'Shared applications' }],
      active_display_id: 'd1',
      active_presentation_id: 'apps',
      ...overrides,
    },
    now,
  );
}

test('generation === 0 and non-positive generations are rejected cleanly by work.ts', async () => {
  const future = Date.now() + 300_000;
  for (const badGen of [0, -1, 1.5, NaN, undefined, null, '5']) {
    assert.throws(
      () =>
        work.normalizeWorkAuthGrant({
          grant_token: 'valid-token',
          expires_at_ms: future,
          generation: badGen,
          role: 'controller',
        }),
      (err) => err?.code === 'invalid-generation',
      `generation ${String(badGen)} must be rejected with invalid-generation`,
    );
  }

  const valid = makeGrant({ generation: 7 });
  assert.equal(valid.generation, 7);

  await assert.rejects(
    () =>
      work.WorkStream.connect(
        { ...valid, generation: 0 },
        { onMedia: () => {} },
        'wss://workstation.local/work/signal',
      ),
    (err) => err?.code === 'invalid-generation',
  );
});

test('approving phase watches both approvalExpiresAtMs and expiresAtMs and transitions on work-authenticated or revoked', async () => {
  const t0 = 1_700_000_000_000;
  const approvingGrant = work.normalizeWorkAuthGrant(
    {
      grant_token: 'approve-token-1',
      expires_at_ms: t0 + 120_000,
      generation: 3,
      role: 'controller',
      approval_required: true,
      approval_pending: true,
      approval_expires_at_ms: t0 + 30_000,
      permissions: { control: true },
    },
    t0,
  );

  // Track both approvalExpiresAtMs and expiresAtMs across approving and streaming phases.
  assert.equal(work.remainingApprovalSeconds(approvingGrant, t0), 30);
  assert.equal(work.checkWorkGrantExpiry('approving', approvingGrant, t0 + 10_000), null);
  assert.equal(work.checkWorkGrantExpiry('approving', approvingGrant, t0 + 30_000), 'approval-expired');
  assert.equal(work.checkWorkGrantExpiry('streaming', approvingGrant, t0 + 30_000), null);
  assert.equal(work.checkWorkGrantExpiry('streaming', approvingGrant, t0 + 120_000), 'expired-grant');

  // When approvalExpiresAtMs is absent or later than expiresAtMs, grant expiry still triggers during approving.
  const noApprovalDeadlineGrant = { ...approvingGrant, approvalExpiresAtMs: null };
  assert.equal(work.checkWorkGrantExpiry('approving', noApprovalDeadlineGrant, t0 + 120_000), 'expired-grant');
  assert.equal(work.checkWorkGrantExpiry('auth', approvingGrant, t0 + 200_000), null);

  // 1) Allow path: opens /work/signal while approving, transitions on work-authenticated -> offer -> answer.
  await withMockWebRtc(async () => {
    const approvedPatches = [];
    const grant = makeGrant({
      approval_required: true,
      approval_pending: true,
      approval_expires_at_ms: Date.now() + 60_000,
    });
    const connectPromise = work.WorkStream.connect(
      grant,
      {
        onMedia: () => {},
        onApproved: (patch) => approvedPatches.push(patch),
      },
      'wss://workstation.local/work/signal',
    );

    const ws = FakeWorkSocket.instances[0];
    assert.ok(ws, 'must open /work/signal immediately during approvalPending');
    assert.deepEqual(ws.protocols, [work.WORK_PROTOCOL]);
    ws.open();

    await new Promise((r) => setTimeout(r, 0));
    assert.equal(ws.sent[0].type, 'work-authenticate');
    assert.equal(ws.sent[0].generation, 5);
    assert.equal(approvedPatches.length, 0, 'not approved until host confirms');

    ws.receive({ type: 'work-authenticated', generation: 5, visit: 11, audience: [] });
    await new Promise((r) => setTimeout(r, 0));
    assert.deepEqual(approvedPatches, [{ approvalPending: false, approvalExpiresAtMs: null }]);
    assert.equal(ws.sent[1].type, 'work-attach');

    ws.receive({ type: 'offer', sdp: 'v=0\r\ns=host-offer\r\n' });
    const live = await connectPromise;
    assert.equal(ws.sent[2].type, 'answer');
    live.teardown();
  });

  // 2) Deny path: host sends revoked during approval -> rejects cleanly with code 'revoked'.
  await withMockWebRtc(async () => {
    let approved = false;
    const grant = makeGrant({
      approval_required: true,
      approval_pending: true,
      approval_expires_at_ms: Date.now() + 60_000,
    });
    const connectPromise = work.WorkStream.connect(
      grant,
      {
        onMedia: () => {},
        onApproved: () => {
          approved = true;
        },
      },
      'wss://workstation.local/work/signal',
    );

    const ws = FakeWorkSocket.instances[0];
    ws.open();
    await new Promise((r) => setTimeout(r, 0));
    ws.receive({ type: 'revoked', message: 'Denied by PC owner.' });

    await assert.rejects(
      () => connectPromise,
      (err) => err?.code === 'revoked' && /Denied by PC owner/.test(err.message),
    );
    assert.equal(approved, false);
    assert.equal(ws.closed, true);
  });

  // 3) Workstation ended during approval -> rejects with code 'workstation-ended'.
  await withMockWebRtc(async () => {
    const grant = makeGrant({
      approval_required: true,
      approval_pending: true,
      approval_expires_at_ms: Date.now() + 60_000,
    });
    const connectPromise = work.WorkStream.connect(
      grant,
      { onMedia: () => {} },
      'wss://workstation.local/work/signal',
    );
    const ws = FakeWorkSocket.instances[0];
    ws.open();
    await new Promise((r) => setTimeout(r, 0));
    ws.receive({ type: 'workstation-ended' });

    await assert.rejects(
      () => connectPromise,
      (err) => err?.code === 'workstation-ended',
    );
    assert.equal(work.describeWorkEnding('workstation-ended').workstationPreserved, false);
  });

  // 4) Approval timer expiry via AbortSignal closes the socket cleanly with 'approval-expired'.
  await withMockWebRtc(async () => {
    const controller = new AbortController();
    const grant = makeGrant({
      approval_required: true,
      approval_pending: true,
      approval_expires_at_ms: Date.now() + 60_000,
    });
    const connectPromise = work.WorkStream.connect(
      grant,
      { onMedia: () => {} },
      'wss://workstation.local/work/signal',
      { signal: controller.signal },
    );
    const ws = FakeWorkSocket.instances[0];
    ws.open();
    await new Promise((r) => setTimeout(r, 0));
    controller.abort('approval-expired');

    await assert.rejects(
      () => connectPromise,
      (err) => err?.code === 'approval-expired',
    );
    assert.equal(ws.closed, true);
  });

  // Work.svelte attaches during approvalPending and tracks expiry via checkWorkGrantExpiry.
  const workSvelteSource = readFileSync(join(workDir, 'Work.svelte'), 'utf8');
  assert.match(workSvelteSource, /checkWorkGrantExpiry\(phase,\s*grant,\s*now\)/);
  assert.match(workSvelteSource, /onApproved:/);
  assert.match(workSvelteSource, /async function handleFileSelected/);
  assert.match(workSvelteSource, /stream\.sendFile\(/);
});

test('work-control datachannel dispatches clipboard replies, file offers/updates, and chunked file uploads', async () => {
  await withMockWebRtc(async () => {
    const clipboardReplies = [];
    const fileOffers = [];
    const transferUpdates = [];
    const grant = makeGrant();

    const connectPromise = work.WorkStream.connect(
      grant,
      {
        onMedia: () => {},
        onClipboardText: (text) => clipboardReplies.push(text),
        onFileOffer: (offer) => fileOffers.push(offer),
        onFileTransferUpdate: (update) => transferUpdates.push(update),
      },
      'wss://workstation.local/work/signal',
    );

    const ws = FakeWorkSocket.instances[0];
    ws.open();
    await new Promise((r) => setTimeout(r, 0));
    ws.receive({ type: 'work-authenticated', generation: 5, visit: 22, audience: [] });
    await new Promise((r) => setTimeout(r, 0));
    ws.receive({ type: 'offer', sdp: 'v=0\r\ns=host-offer\r\n' });
    const live = await connectPromise;

    const pc = FakePeerConnection.instances[0];
    const clientControl = pc.channels.find((c) => c.label === work.WORK_CONTROL_LABEL);
    assert.ok(clientControl, 'client must create work-control datachannel');
    assert.equal(typeof clientControl.onmessage, 'function', 'work-control must bind onmessage');

    // Clipboard response on client-initiated channel.
    live.requestClipboardText();
    assert.deepEqual(clientControl.sent[0], { type: 'clipboard_read' });
    clientControl.deliver({ type: 'clipboard-text', text: 'copied on workstation' });
    assert.deepEqual(clipboardReplies, ['copied on workstation']);

    // Host file offer + transfer status update on client-initiated channel.
    clientControl.deliver({
      type: 'file-offer',
      transfer_id: 'host-dl-1',
      files: [{ name: 'design.png', size: 12345, mime: 'image/png' }],
    });
    assert.deepEqual(fileOffers, [
      {
        transferId: 'host-dl-1',
        files: [{ name: 'design.png', size: 12345, mime: 'image/png' }],
        totalBytes: 12345,
      },
    ]);

    clientControl.deliver({
      type: 'file-transfer-update',
      transfer_id: 'wf-5-1',
      state: 'completed',
      name: 'upload.bin',
      bytes_transferred: 2500,
      total_bytes: 2500,
    });
    assert.deepEqual(transferUpdates, [
      {
        transferId: 'wf-5-1',
        state: 'completed',
        name: 'upload.bin',
        bytesTransferred: 2500,
        totalBytes: 2500,
        message: undefined,
      },
    ]);

    // Host-initiated work-control datachannel via pc.ondatachannel must also dispatch messages.
    const hostControl = new FakeDataChannel(work.WORK_CONTROL_LABEL);
    pc.ondatachannel({ channel: hostControl });
    hostControl.deliver({ type: 'clipboard-text', text: 'from host-initiated dc' });
    assert.deepEqual(clipboardReplies, ['copied on workstation', 'from host-initiated dc']);

    // Chunked/framed file upload via sendFile (2500 bytes at 1024-byte chunks -> start + 3 chunks + end).
    const payload = new Uint8Array(2500);
    for (let i = 0; i < payload.length; i += 1) payload[i] = i & 0xff;
    const progressEvents = [];
    const sendResult = await live.sendFile(
      {
        name: 'upload.bin',
        size: payload.byteLength,
        type: 'application/octet-stream',
        arrayBuffer: async () => payload.buffer,
      },
      (p) => progressEvents.push(p.bytesTransferred),
      1024,
    );

    assert.equal(sendResult.totalBytes, 2500);
    assert.equal(sendResult.totalChunks, 3);
    assert.deepEqual(progressEvents, [1024, 2048, 2500]);

    assert.equal(hostControl.sent.length, 5);
    assert.equal(hostControl.sent[0].type, 'file_transfer_start');
    assert.equal(hostControl.sent[0].transfer_id, sendResult.transferId);
    assert.equal(hostControl.sent[0].generation, 5);
    assert.equal(hostControl.sent[0].total_chunks, 3);
    assert.equal(hostControl.sent[0].size, 2500);

    // Reassemble chunks from base64 and verify byte-exact integrity.
    const reassembled = [];
    for (let seq = 0; seq < 3; seq += 1) {
      const frame = hostControl.sent[seq + 1];
      assert.equal(frame.type, 'file_transfer_chunk');
      assert.equal(frame.seq, seq);
      assert.equal(frame.transfer_id, sendResult.transferId);
      const bin = atob(frame.data);
      for (let j = 0; j < bin.length; j += 1) reassembled.push(bin.charCodeAt(j));
    }
    assert.deepEqual(new Uint8Array(reassembled), payload);

    assert.deepEqual(hostControl.sent[4], {
      type: 'file_transfer_end',
      transfer_id: sendResult.transferId,
      total_chunks: 3,
      total_bytes: 2500,
    });

    live.teardown();
  });

  // Permission enforcement: viewer or missing files_write/clipboard_read must block sendFile & drop clipboard replies.
  await withMockWebRtc(async () => {
    const clipboardReplies = [];
    const restrictedGrant = makeGrant({
      permissions: {
        control: true,
        clipboard_read: false,
        clipboard_write: false,
        files_read: false,
        files_write: false,
      },
    });
    const connectPromise = work.WorkStream.connect(
      restrictedGrant,
      {
        onMedia: () => {},
        onClipboardText: (text) => clipboardReplies.push(text),
      },
      'wss://workstation.local/work/signal',
    );
    const ws = FakeWorkSocket.instances[0];
    ws.open();
    await new Promise((r) => setTimeout(r, 0));
    ws.receive({ type: 'work-authenticated', generation: 5, visit: 23, audience: [] });
    await new Promise((r) => setTimeout(r, 0));
    ws.receive({ type: 'offer', sdp: 'v=0\r\ns=host-offer\r\n' });
    const live = await connectPromise;

    const pc = FakePeerConnection.instances[0];
    const control = pc.channels.find((c) => c.label === work.WORK_CONTROL_LABEL);
    control.deliver({ type: 'clipboard-text', text: 'must be ignored' });
    assert.deepEqual(clipboardReplies, []);

    await assert.rejects(
      () =>
        live.sendFile({
          name: 'blocked.txt',
          size: 4,
          type: 'text/plain',
          arrayBuffer: async () => new Uint8Array([1, 2, 3, 4]).buffer,
        }),
      (err) => err?.code === 'files-write-denied',
    );
    assert.equal(control.sent.length, 0);
    live.teardown();
  });
});
