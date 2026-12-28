package com.limelight.utils;

import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;

import com.limelight.LimeLog;
import com.limelight.nativeapi.HiddenStore;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Last successful export destination, kept separately for each PC and launcher. A stored export
 * is kept in sync with the PC's games ({@link FrontendSync}) until the user stops it.
 */
public final class FrontendExportStore {
    static final String PREFERENCES = "frontend_exports";
    private static final String ONLY_FAVOURITES = ":favourites";
    private static final String LEGACY_DIR = "frontend_legacy";
    // Guards check-then-write against "Stop syncing" on the UI thread; never held across I/O.
    private static final Object LOCK = new Object();
    private static final Object LEGACY_LOCK = new Object();

    private final Context context;
    private final SharedPreferences preferences;
    private final String hostUuid;
    private final String key;

    public FrontendExportStore(Context context, String hostUuid, FrontendLauncher launcher) {
        this.context = context.getApplicationContext();
        preferences = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
        this.hostUuid = hostUuid;
        key = hostUuid + ":" + launcher.name();
    }

    public Uri romsTree() { return read(":roms"); }
    public Uri esdeTree() { return read(":esde"); }

    /** The app set of the last export, so an unchanged list exports nothing. */
    public String fingerprint() { return preferences.getString(key + ":apps", null); }

    boolean isCurrent(String expected) {
        return expected.equals(fingerprint())
                && preferences.getBoolean(key + ":digests", false)
                && !preferences.getBoolean(key + ":interrupted", false);
    }

    private static boolean pendingLegacy(SharedPreferences preferences, String key) {
        return preferences.getString(key + ":roms", null) != null
                && !preferences.getBoolean(key + ":failed", false)
                && !preferences.getBoolean(key + ":digests", false);
    }

    private static boolean hasPendingLegacy(Context context, String hostUuid) {
        SharedPreferences preferences = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
        for (FrontendLauncher launcher : FrontendLauncher.values()) {
            if (pendingLegacy(preferences, hostUuid + ":" + launcher.name())) return true;
        }
        return false;
    }

    /** A new process has no previous permission answer to signal restoration, and a saved export
     * with no checksum proof still needs its first 8.1.6 verification. */
    public static boolean needsRetry(Context context, String hostUuid) {
        SharedPreferences preferences = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE);
        boolean pending = false;
        for (FrontendLauncher launcher : FrontendLauncher.values()) {
            String key = hostUuid + ":" + launcher.name();
            if (preferences.getBoolean(key + ":interrupted", false)) return true;
            if (pendingLegacy(preferences, key)) pending = true;
        }
        return pending && FrontendExporter.canCheckLegacy(context, hostUuid);
    }

    static final class LegacyState {
        final Set<Integer> hidden;
        final Map<Integer, String> art;

        LegacyState(Set<Integer> hidden, Map<Integer, String> art) {
            this.hidden = hidden;
            this.art = art;
        }
    }

    private static File legacyStateFile(File filesDir, String hostUuid) {
        return new File(new File(filesDir, LEGACY_DIR), Uri.encode(hostUuid));
    }

    private static JSONArray idsJson(Set<Integer> ids) {
        JSONArray array = new JSONArray();
        if (ids != null) {
            for (Integer id : ids) {
                if (id != null) array.put(id);
            }
        }
        return array;
    }

    private static JSONObject readLegacyState(File file) {
        if (!file.isFile()) return null;
        try (InputStream in = new FileInputStream(file)) {
            String raw = CacheHelper.readInputStreamToString(in);
            return raw.isEmpty() ? null : new JSONObject(raw);
        } catch (IOException | JSONException e) {
            return null;
        }
    }

    private static void writeLegacyState(File file, JSONObject state) {
        File parent = file.getParentFile();
        if (parent != null) parent.mkdirs();
        try (OutputStream out = new FileOutputStream(file)) {
            out.write(state.toString().getBytes(StandardCharsets.UTF_8));
        } catch (IOException ignored) {
        }
    }

    /** Keeps the hidden set this PC had before a local change while an 8.1.6 check is pending. */
    public static void rememberLegacyHidden(Context context, String hostUuid, Set<Integer> hidden) {
        if (context == null || hostUuid == null || !hasPendingLegacy(context, hostUuid)) return;
        rememberLegacyHidden(context.getFilesDir(), hostUuid, hidden);
    }

    /** Same for a caller that only knows the repository's files directory. */
    public static void rememberLegacyHidden(File filesDir, String hostUuid, Set<Integer> hidden) {
        if (filesDir == null || hostUuid == null) return;
        File file = legacyStateFile(filesDir, hostUuid);
        synchronized (LEGACY_LOCK) {
            JSONObject state = readLegacyState(file);
            if (state == null) state = new JSONObject();
            if (state.has("hidden")) return;
            try {
                state.put("hidden", idsJson(hidden));
                writeLegacyState(file, state);
            } catch (JSONException ignored) {
            }
        }
    }

    /** Keeps a cover's key before it changes while an 8.1.6 check is pending. */
    public static void rememberLegacyArt(Context context, String hostUuid, int appId, String artKey) {
        if (context == null || hostUuid == null || artKey == null || !hasPendingLegacy(context, hostUuid)) return;
        File file = legacyStateFile(context.getFilesDir(), hostUuid);
        synchronized (LEGACY_LOCK) {
            JSONObject state = readLegacyState(file);
            if (state == null) state = new JSONObject();
            try {
                if (!state.has("hidden")) {
                    state.put("hidden", idsJson(new HiddenStore.Preferences(context).of(hostUuid)));
                }
                JSONObject art = state.optJSONObject("art");
                if (art == null) {
                    art = new JSONObject();
                    state.put("art", art);
                }
                String id = String.valueOf(appId);
                if (!art.has(id)) art.put(id, artKey);
                writeLegacyState(file, state);
            } catch (JSONException ignored) {
            }
        }
    }

    LegacyState legacyState() {
        File file = legacyStateFile(context.getFilesDir(), hostUuid);
        synchronized (LEGACY_LOCK) {
            JSONObject state = readLegacyState(file);
            if (state == null) return null;
            Set<Integer> hidden = null;
            JSONArray array = state.optJSONArray("hidden");
            if (array != null) {
                hidden = new HashSet<>();
                for (int i = 0; i < array.length(); i++) hidden.add(array.optInt(i));
            }
            Map<Integer, String> art = new HashMap<>();
            JSONObject savedArt = state.optJSONObject("art");
            if (savedArt != null) {
                for (Iterator<String> keys = savedArt.keys(); keys.hasNext(); ) {
                    String id = keys.next();
                    try {
                        art.put(Integer.parseInt(id), savedArt.optString(id));
                    } catch (NumberFormatException ignored) {
                    }
                }
            }
            if (hidden == null && art.isEmpty()) return null;
            return new LegacyState(hidden, art);
        }
    }

    private static void clearLegacyState(Context context, String hostUuid) {
        File file = legacyStateFile(context.getFilesDir(), hostUuid);
        synchronized (LEGACY_LOCK) {
            file.delete();
        }
    }

    /** Only the original destination and its pre-digest catalogue can vouch for a plain marker.
     * Later syncs may have left unverified entries alone, so their app sets cannot stand in. */
    String legacyFingerprint(Uri roms, Uri esde) {
        return !preferences.getBoolean(key + ":digests", false) && sameFolders(roms, esde)
                ? fingerprint() : null;
    }

    /** Syncing stopped because the folder could not be written; a successful export resumes it. */
    public boolean failed() { return preferences.getBoolean(key + ":failed", false); }

    private Uri read(String suffix) {
        String value = preferences.getString(key + suffix, null);
        return value == null ? null : Uri.parse(value);
    }

    /**
     * Covers Nightjar wrote into this export's ES-DE folder, by file name, with the cover's asset
     * key. Only these are ever replaced or removed; empty when the export goes to another folder.
     */
    public Map<String, String> covers(Uri esde) {
        Map<String, String> covers = new HashMap<>();
        Uri stored = esdeTree();
        if (esde == null || !esde.equals(stored)) return covers;
        String value = preferences.getString(key + ":covers", "");
        for (String line : value.split("\n")) {
            int tab = line.indexOf('\t');
            if (tab > 0) covers.put(line.substring(0, tab), line.substring(tab + 1));
        }
        return covers;
    }

    public void save(Uri roms, Uri esde) {
        save(roms, esde, null, new HashMap<String, String>());
    }

    private static String encodeCovers(Map<String, String> covers) {
        StringBuilder coverList = new StringBuilder();
        for (Map.Entry<String, String> cover : covers.entrySet()) {
            coverList.append(cover.getKey()).append('\t').append(cover.getValue()).append('\n');
        }
        return coverList.toString();
    }

    /** Completed writes outlive the process. Keep their cover proofs and force a fresh scan,
     * without replacing the last successful catalogue or consuming its 8.1.6 ownership evidence. */
    void interrupted(Uri roms, Uri esde, Map<String, String> covers, boolean mediaChanged) {
        String records = encodeCovers(covers);
        synchronized (LOCK) {
            // A manual export can change either tree independently of the other.
            boolean sameMedia = esde != null && esde.equals(esdeTree());
            if (!roms.equals(romsTree()) && !(sameMedia && mediaChanged)) return;
            SharedPreferences.Editor update = preferences.edit().putBoolean(key + ":interrupted", true);
            if (sameMedia) update.putString(key + ":covers", records);
            update.apply();
        }
    }

    public void save(Uri roms, Uri esde, String fingerprint, Map<String, String> covers) {
        String records = encodeCovers(covers);
        Uri oldRoms;
        Uri oldEsde;
        synchronized (LOCK) {
            oldRoms = romsTree();
            oldEsde = esdeTree();
            preferences.edit().putString(key + ":roms", roms.toString())
                    .putString(key + ":esde", esde == null ? null : esde.toString())
                    .putString(key + ":apps", fingerprint)
                    .putBoolean(key + ":digests", true)
                    .putString(key + ":covers", records)
                    .remove(key + ":interrupted")
                    .remove(key + ":failed").apply();
        }
        if (!hasPendingLegacy(context, hostUuid)) clearLegacyState(context, hostUuid);
        releaseUnused(oldRoms);
        releaseUnused(oldEsde);
    }

    /** Saves a background sync's result unless the user stopped syncing or moved the export meanwhile. */
    boolean saveIfUnchanged(Uri roms, Uri esde, String fingerprint, Map<String, String> covers) {
        synchronized (LOCK) {
            if (!sameFolders(roms, esde) || failed()) {
                return false;
            }
            save(roms, esde, fingerprint, covers);
            return true;
        }
    }

    /**
     * Stops syncing this export after its folders failed. False when the user stopped syncing or
     * picked other folders meanwhile: that export is not marked, and nothing is to be reported.
     */
    public boolean markFailed(Uri roms, Uri esde) {
        synchronized (LOCK) {
            if (!sameFolders(roms, esde)) return false;
            preferences.edit().putBoolean(key + ":failed", true).apply();
            return true;
        }
    }

    public boolean sameFolders(Uri roms, Uri esde) {
        return roms.equals(romsTree()) && (esde == null ? esdeTree() == null : esde.equals(esdeTree()));
    }

    /** Stops syncing: the destination is forgotten and the files stay where they are. */
    public void forget() {
        Uri roms = romsTree();
        Uri esde = esdeTree();
        synchronized (LOCK) {
            preferences.edit().remove(key + ":roms").remove(key + ":esde").remove(key + ":apps")
                    .remove(key + ":interrupted")
                    .remove(key + ":digests").remove(key + ":covers").remove(key + ":failed").apply();
        }
        if (!hasPendingLegacy(context, hostUuid)) clearLegacyState(context, hostUuid);
        releaseUnused(roms);
        releaseUnused(esde);
    }

    /** Launchers this PC was exported to, in menu order. */
    public static List<FrontendLauncher> exported(Context context, String hostUuid) {
        List<FrontendLauncher> launchers = new ArrayList<>();
        for (FrontendLauncher launcher : FrontendLauncher.values()) {
            if (new FrontendExportStore(context, hostUuid, launcher).romsTree() != null) launchers.add(launcher);
        }
        return launchers;
    }

    /** Whether only this PC's favourites go to launchers, to all of them alike. */
    public static boolean onlyFavourites(Context context, String hostUuid) {
        return context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getBoolean(hostUuid + ONLY_FAVOURITES, false);
    }

    public static void setOnlyFavourites(Context context, String hostUuid, boolean only) {
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit().putBoolean(hostUuid + ONLY_FAVOURITES, only).apply();
    }

    /** The PC was removed: stop syncing all of its exports. */
    public static void forgetHost(Context context, String hostUuid) {
        for (FrontendLauncher launcher : exported(context, hostUuid)) {
            new FrontendExportStore(context, hostUuid, launcher).forget();
        }
        clearLegacyState(context, hostUuid);
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit().remove(hostUuid + ONLY_FAVOURITES).apply();
    }

    /** Persisted folder grants are limited; give one back once no export uses it. */
    private void releaseUnused(Uri tree) {
        if (tree == null || preferences.getAll().containsValue(tree.toString())) return;
        try {
            context.getContentResolver().releasePersistableUriPermission(tree,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        } catch (SecurityException e) {
            // Never persisted (the provider only granted that visit): nothing to give back.
            LimeLog.info("Frontend folder had no persisted access to release");
        }
    }
}
