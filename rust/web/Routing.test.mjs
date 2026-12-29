import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

const server = await createTestServer({ configFile: false });
const { schema } = await server.ssrLoadModule('/src/lib/settings-schema.ts');
const { audioRoute, displayControl, pictureRoute, recoveryBeside, restoreChord } = await server.ssrLoadModule('/src/components/settings/routing.ts');
const { computeChanges, currentValues, withHostGates } = await server.ssrLoadModule('/src/components/settings/values.ts');

const intel = { name: 'Intel', vendor: 0x8086, pnp_id: 'pci1' };
const amd = { name: 'Radeon', vendor: 0x1002, pnp_id: 'pci2' };
const meta = {
  capture_status: { displays: [{ primary: true, friendly_name: 'Desk', adapter: 'Intel', device_id: 'abc' }] },
  features: { virtual_display_os: false },
  gpus: [intel, amd],
  audio_sinks: [{ id: 'loop', name: 'Headset' }],
};
const values = (edits) => withHostGates(currentValues(schema.settings, edits, {}), meta);
const assertMatches = (actual, expected) => {
  for (const [key, value] of Object.entries(expected)) assert.deepEqual(actual[key], value, key);
};

test('hybrid PC, display-bound capture, window capture and virtual display use the edited host choices', () => {
  assertMatches(pictureRoute(values({}), meta), { capture: 'wgc', gpu: 'Radeon', display: 'Desk', encoder: 'amf' });
  assertMatches(pictureRoute(values({ capture: 'dxgi' }), meta), { capture: 'ddx', gpu: 'Intel', encoder: 'qsv' });
  assertMatches(pictureRoute(values({ capture: 'ddx', capture_window: 'focus' }), meta), { capture: 'wgc', window: true });
  assertMatches(pictureRoute(values({ virtual_display_mode: 'shared' }), meta), { capture: 'idd-push', display: 'Virtual display' });
});

test('the preview accounts for driver readiness and headless hosts', () => {
  const virtual = values({ virtual_display_mode: 'per_client' });
  const unavailable = { ...meta, virtual_display: { capable: true, ready: false, reason: '', protocol: '' } };
  assert.equal(pictureRoute(virtual, unavailable).display, 'Desk');
  assert.equal(pictureRoute(values({ virtual_display_mode: 'disabled' }), {
    ...meta, capture_status: { ...meta.capture_status, displays: [] },
  }).display, 'Virtual display');
  assert.equal(pictureRoute(values({}), null).display, 'Automatic');
});

test('PnP takes priority, incomplete inventories are not evidence of disconnection and the encoder stays pinned', () => {
  const saved = { adapter_pnp_id: 'OLD', adapter_name: 'Intel', encoder: 'nvenc' };
  const draft = values(saved);
  assertMatches(pictureRoute(draft, meta), { missing: true, encoder: 'nvenc' });
  assertMatches(pictureRoute(values({ ...saved, adapter_pnp_id: 'PCI2' }), meta), { missing: false, gpu: 'Radeon' });
  assert.equal(pictureRoute(values({ adapter_name: 'Gone' }), meta).missing, true);
  for (const gpus of [null, [{ ...meta.gpus[0], pnp_id: null }]]) {
    assert.equal(pictureRoute(draft, { ...meta, gpus }).missing, false);
  }
  assert.equal(pictureRoute(draft, { ...meta, gpu_error: 'checking' }).missing, false);
  const reset = { adapter_pnp_id: null, adapter_name: null };
  const settings = new Map(schema.settings.map(item => [item.key, item]));
  assert.deepEqual(computeChanges(settings, reset, saved), reset);
  assert.deepEqual(computeChanges(settings, { dd_config_revert_delay: 3000 }, {}), { dd_config_revert_delay: 3000 });
});

test('paused timeout follows effective retention and Quick Suspend, hold requires Exclusive', () => {
  const timeout = 'dd_paused_virtual_display_timeout_secs';
  const hold = 'dd_hold_layout_while_paused';
  const keep = values({ virtual_display_mode: 'shared', dd_disconnect_behavior: 'keep_while_paused' });
  assert.equal(displayControl(timeout, values({})), false);
  assert.equal(displayControl(timeout, values({ quick_suspend: 'manual' })), true);
  assert.equal(displayControl(hold, keep), true);
  assert.equal(displayControl(timeout, keep), false);
  assert.equal(displayControl(timeout, { ...keep, [hold]: true }), true);
  assert.equal(displayControl(hold, { ...keep, virtual_display_layout: 'extended' }), false);
  assert.equal(displayControl(timeout, { ...keep, virtual_display_layout: 'extended' }), true);
  assert.equal(recoveryBeside('virtual_display_layout', keep), true);
  assert.equal(recoveryBeside('dd_configuration_option', { dd_configuration_option: 'ensure_only_display' }), true);
});

test('recovery shows the actual chord including legacy implicit modifiers', () => {
  assert.equal(restoreChord('F9'), 'Ctrl+Alt+Shift+F9');
  assert.equal(restoreChord('Win+F12'), 'Win+F12');
  assert.equal(restoreChord('None+F9'), 'F9');
  for (const value of ['off', '', '0', 'unknown']) assert.equal(restoreChord(value), '');
});

test('PC playback bypasses the explicit sink and capture-only takes priority over automatic speakers', () => {
  const settings = { audio_sink: 'Desk', audio_sink_capture_only: true };
  assert.deepEqual(audioRoute({ ...settings, virtual_sink: 'loop' }, meta), { pc: 'Desk', quiet: 'Headset', explicit: true });
  assert.equal(audioRoute(settings, meta).quiet, 'Desk');
  assert.equal(audioRoute({}, meta).pc, 'System default');
});
