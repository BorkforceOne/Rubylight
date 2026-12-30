// Only what a Mac host acts on. Everything else stays a known key (a profile moved from another PC
// keeps it) but has no control.
import type { Setting } from '../settings-types';
import { linuxSettings } from './linux';

const offered = new Set([
  'updates', 'update_check_interval', 'update_check_time', 'notify_pre_releases',
  'sunshine_name', 'enable_pairing', 'min_log_level', 'log_path',
  'quick_suspend', 'dvr_enabled', 'dvr_ring_seconds', 'dvr_max_ram_mb', 'dvr_quota_gb', 'dvr_directory',
  'webrtc_server', 'webrtc_port', 'webrtc_media_port',
  'port', 'address_family', 'bind_address', 'enable_discovery', 'upnp',
  'lan_encryption_mode', 'wan_encryption_mode', 'ping_timeout',
  'virtual_display_mode', 'privacy_curtain_mode', 'privacy_curtain_required', 'output_name', 'hevc_mode', 'av1_mode', 'max_bitrate', 'bitrate_adaptation', 'fec_percentage',
  'stream_audio', 'audio_capture_mode', 'play_audio_on_pc', 'audio_night_mode',
  'keyboard', 'mouse', 'high_resolution_scrolling',
  'controller', 'forward_rumble', 'back_button_timeout', 'guide_button_chord',
  'clipboard_image', 'clipboard_image_max_mb',
  'file_transfer', 'file_transfer_dir', 'file_transfer_max_mb', 'shared_folders',
  'origin_web_ui_allowed', 'csrf_allowed_origins', 'session_token_ttl_seconds', 'remember_me_refresh_token_ttl_seconds',
  'global_prep_cmd', 'exit_timeout', 'game_exit_grace_secs', 'steam_big_picture',
  'steam_enabled', 'library_auto_sync', 'library_autosync_remove_uninstalled', 'library_sync_all_installed',
  'library_recent_games', 'library_recent_max_age_days', 'steam_include_tools', 'steam_include_shortcuts', 'steam_exclude_games',
  'library_epic_enabled', 'epic_exclude_games', 'library_gog_enabled', 'gog_exclude_games',
  'library_local_folders', 'library_local_exclude', 'library_rom_profiles', 'steamgriddb_api_key',
]);

function adapt(setting: Setting): Setting {
  switch (setting.key) {
    case 'library_local_folders':
      return { ...setting, description: 'Folders containing one game per subfolder.', details: undefined };
    case 'library_epic_enabled':
      return { ...setting, description: 'Sync games installed through the Epic Games Launcher or Heroic Games Launcher.' };
    case 'virtual_display_mode': {
      const { control } = setting;
      return {
        ...setting,
        details: 'Automatic creates one virtual display per device. Shared uses a single virtual screen for all clients.',
        control: control.kind === 'select'
          ? { ...control, options: control.options.map((item) => (item.value === '' ? { ...item, label: 'Automatic (per device)' } : item)) }
          : control,
        defaultText: 'One for each device',
      };
    }
    case 'privacy_curtain_mode': {
      const { control } = setting;
      return {
        ...setting,
        details: undefined,
        control: control.kind === 'select'
          ? { ...control, options: control.options.filter(({ value }) => value !== 'poster') }
          : control,
      };
    }
    case 'audio_capture_mode': {
      const { control } = setting;
      return {
        ...setting,
        description: '',
        details: undefined,
        control: control.kind === 'select'
          ? { ...control, options: control.options.filter(({ value }) => value === 'system' || value === 'game') }
          : control,
      };
    }
    case 'play_audio_on_pc':
      return {
        ...setting,
        description: "Keep audio playing on this Mac's speakers while streaming instead of muting them.",
        details: undefined,
      };
    case 'controller':
      return {
        ...setting,
        description: 'Let connected devices play with their controllers on this Mac. Games see each one as a DualSense. Needs the free app MacUSBIP (USBIP Client) in Applications.',
      };
    case 'output_name':
      return { ...setting, details: 'Streams fail to start if the selected monitor is unplugged.' };
    default:
      return setting;
  }
}

export function macSettings(settings: Setting[]): Setting[] {
  return linuxSettings(settings).filter(({ key }) => offered.has(key)).map(adapt);
}
