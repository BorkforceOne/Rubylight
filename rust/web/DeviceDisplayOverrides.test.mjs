import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

const server = await createTestServer({ configFile: false });
const { toDraft, changes, deviceLayer, validDisplayMode, DISPLAY_OVERRIDE_OPTIONS } = await server.ssrLoadModule('/src/components/devices/device.ts');
const client = extra => ({ uuid: 'u', name: 'Phone', perm: 0x071f1f00, enabled: true, connected: false, ...extra });

test('device display modes show readable dimensions and keep the original wire format', () => {
  const draft = toDraft(client({ display_mode: '2560x1600x59.94' }));
  assert.equal(draft.display_mode, '2560 × 1600 × 59.94');
  assert.equal(validDisplayMode(draft.display_mode), true);
  assert.equal(validDisplayMode('1920 × 1080 × 59.9401'), false);
  assert.deepEqual(changes(draft, { ...draft, display_mode: '2560x1600x59.94' }), {});
  assert.deepEqual(changes(draft, { ...draft, display_mode: '1920 × 1080 × 120' }), { display_mode: '1920x1080x120' });
});

test('a device follows the host rotation and scale until it sets its own', () => {
  const draft = toDraft(client({}));
  assert.deepEqual(draft.display, { dd_rotation_option: '', dd_manual_rotation: '', dd_virtual_display_scale: '' });
  assert.deepEqual(changes(draft, { ...draft }), {});
});

test('the selects offer what the host settings offer', () => {
  assert.deepEqual(DISPLAY_OVERRIDE_OPTIONS.dd_rotation_option.map(o => o.value), ['disabled', 'auto', 'manual']);
  assert.deepEqual(DISPLAY_OVERRIDE_OPTIONS.dd_manual_rotation.map(o => o.value), ['0', '90', '180', '270']);
  assert.deepEqual(DISPLAY_OVERRIDE_OPTIONS.dd_virtual_display_scale.slice(0, 2).map(o => o.value), ['0', '-1']);
});

test('choosing a rotation and a scale keeps the device other overrides and preset', () => {
  const before = toDraft(client({ config_overrides: { max_bitrate: 20000, stream_preset: 'balanced' } }));
  const after = { ...before, display: { dd_rotation_option: 'manual', dd_manual_rotation: '90', dd_virtual_display_scale: '150' } };
  assert.deepEqual(changes(before, after), {
    config_overrides: {
      max_bitrate: 20000,
      dd_rotation_option: 'manual',
      dd_manual_rotation: 90,
      dd_virtual_display_scale: 150,
      stream_preset: 'balanced',
    },
  });
});

test('one control holds the virtual display of a device, wherever an earlier console saved it', () => {
  for (const [stored, shown] of [[{ virtual_display_mode: 'disabled' }, 'disabled'], [{ dd_activate_virtual_display: true }, 'per_client']]) {
    const before = toDraft(client({ config_overrides: { max_bitrate: 20000, ...stored } }));
    assert.equal(before.virtual_display_mode, shown);
    assert.deepEqual(before.other_overrides, { max_bitrate: 20000 });
    // Untouched, it goes back as stored, also beside another change.
    assert.deepEqual(changes(before, { ...before, name: 'Tablet' }), { name: 'Tablet' });
    assert.deepEqual(changes(before, { ...before, other_overrides: { max_bitrate: 30000 } }), { config_overrides: { max_bitrate: 30000, ...stored } });
    assert.deepEqual(changes(before, { ...before, virtual_display_mode: 'shared' }), { virtual_display_mode: 'shared', config_overrides: { max_bitrate: 20000 } });
    assert.deepEqual(changes(before, { ...before, virtual_display_mode: '' }), { config_overrides: { max_bitrate: 20000 } });
  }
  // The host reads the device's own field first.
  const own = client({ virtual_display_mode: 'shared', config_overrides: { virtual_display_mode: 'disabled' } });
  assert.equal(toDraft(own).virtual_display_mode, 'shared');
  assert.equal(deviceLayer(own).virtual_display_mode, 'shared');
  assert.equal(deviceLayer(client({ virtual_display_mode: 'global' })).virtual_display_mode, undefined);
});

test('stored values are read back, and going back to the host setting removes them', () => {
  const before = toDraft(client({ config_overrides: { dd_rotation_option: 'Auto', dd_virtual_display_scale: -1 } }));
  assert.equal(before.display.dd_rotation_option, 'auto');
  assert.equal(before.display.dd_virtual_display_scale, '-1');
  assert.equal('dd_rotation_option' in before.other_overrides, false);
  // Untouched, they go back as stored, spelling included.
  assert.deepEqual(changes(before, { ...before, name: 'Tablet' }), { name: 'Tablet' });
  const cleared = { ...before, display: { ...before.display, dd_rotation_option: '' } };
  assert.deepEqual(changes(before, cleared), { config_overrides: { dd_virtual_display_scale: -1 } });
  const none = { ...cleared, display: { ...cleared.display, dd_virtual_display_scale: '' } };
  assert.deepEqual(changes(before, none), { config_overrides: null });
});

test('a stored value the console cannot show goes back as stored', () => {
  for (const stored of ['sideways', 45, true]) {
    const before = toDraft(client({ config_overrides: { dd_manual_rotation: stored } }));
    assert.deepEqual(changes(before, { ...before, name: 'Tablet' }), { name: 'Tablet' }, String(stored));
    const picked = { ...before, display: { ...before.display, dd_manual_rotation: '180' } };
    assert.deepEqual(changes(before, picked), { config_overrides: { dd_manual_rotation: 180 } }, String(stored));
  }
});
