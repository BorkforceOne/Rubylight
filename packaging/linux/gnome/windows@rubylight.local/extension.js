// SPDX-License-Identifier: GPL-3.0-only
// Rubylight Windows, 2026-12-24. The user enables this extension in GNOME Shell.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const xml = `<node><interface name="org.rubylight.Windows">
    <method name="ListWindows"><arg type="a(suss(iiii)bbb)" direction="out"/></method>
    <method name="ResolveWindow">
        <arg type="s" direction="in"/><arg type="t" direction="out"/>
    </method>
</interface></node>`;

async function fileId(path) {
    const info = await Gio.File.new_for_path(path).query_info_async(
        'id::file', Gio.FileQueryInfoFlags.NONE, GLib.PRIORITY_DEFAULT, null);
    return info.get_attribute_string('id::file');
}

// The bus supplies the caller identity. Compare the actual executable's file
// identity, following /proc's symlink, rather than a name or command line.
async function isHost(sender) {
    const reply = await Gio.DBus.session.call('org.freedesktop.DBus',
        '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'GetConnectionCredentials',
        new GLib.Variant('(s)', [sender]), new GLib.VariantType('(a{sv})'),
        Gio.DBusCallFlags.NONE, 400, null);
    const [credentials] = reply.deepUnpack();
    const pid = credentials.ProcessID?.get_uint32();
    if (!pid || credentials.UnixUserID?.get_uint32() !== Gio.Credentials.new().get_unix_user())
        return false;
    const [host, caller] = await Promise.all([
        fileId('/usr/lib/rubylight/butterpollo'), fileId(`/proc/${pid}/exe`),
    ]);
    return !!host && host === caller;
}

function windows() {
    const workspace = global.workspace_manager.get_active_workspace();
    const list = global.display.get_tab_list(Meta.TabList.NORMAL_ALL, workspace);
    return global.display.sort_windows_by_stacking(list).reverse().filter(w =>
        !w.is_override_redirect() && w.get_pid() > 0 &&
        (w.minimized || w.showing_on_its_workspace()));
}

export default class RubylightWindows extends Extension {
    enable() {
        this._known = new Map();
        this._api = Gio.DBusExportedObject.wrapJSObject(xml, this);
        this._api.export(Gio.DBus.session, '/org/rubylight/Windows');
    }

    disable() {
        this._api.unexport();
        this._api = null;
        this._known.clear();
    }

    async _respond(invocation, result) {
        const api = this._api;
        const allowed = await isHost(invocation.get_sender()).catch(() => false);
        if (!allowed || !api || this._api !== api) {
            invocation.return_dbus_error('org.freedesktop.DBus.Error.AccessDenied',
                'The installed Rubylight host is required');
            return;
        }
        try {
            invocation.return_value(result());
        } catch {
            invocation.return_dbus_error('org.freedesktop.DBus.Error.Failed',
                'The GNOME window list changed');
        }
    }

    ListWindowsAsync(_params, invocation) {
        this._respond(invocation, () => {
            const next = new Map();
            const rows = windows().map(w => {
                const id = w.get_id();
                const pid = w.get_pid();
                const previous = this._known.get(id);
                // Hex strings retain all bits across the JavaScript/D-Bus boundary.
                const token = previous?.pid === pid ? previous.token :
                    GLib.uuid_string_random().replaceAll('-', '').slice(-16);
                next.set(id, {pid, token});
                const {x, y, width, height} = w.get_frame_rect();
                return [token, pid, w.get_gtk_application_id() || w.get_wm_class() || '',
                    w.get_title() || '', [x, y, width, height], w.has_focus(),
                    w.is_fullscreen(), w.minimized];
            });
            this._known = next;
            return new GLib.Variant('(a(suss(iiii)bbb))', [rows]);
        });
    }

    ResolveWindowAsync([token], invocation) {
        this._respond(invocation, () => {
            // An old token cannot be resolved by a new Shell or extension instance.
            const matches = windows().filter(w => {
                const known = this._known.get(w.get_id());
                return known?.token === token && known.pid === w.get_pid();
            });
            return new GLib.Variant('(t)', [matches.length === 1 ? matches[0].get_id() : 0]);
        });
    }
}
