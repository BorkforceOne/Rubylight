package com.limelight.utils;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;

import com.limelight.BuildConfig;
import com.limelight.LimeLog;
import com.limelight.R;
import com.limelight.grid.assets.CachedAppAssetLoader;
import com.limelight.grid.assets.ChosenPictures;
import com.limelight.grid.assets.DiskAssetLoader;
import com.limelight.grid.assets.NetworkAssetLoader;
import com.limelight.nativeapi.ConsoleRepository;
import com.limelight.nativeapi.HiddenStore;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.http.HostCapabilities;
import com.limelight.nvstream.http.NvApp;
import com.limelight.nvstream.http.NvHTTP;
import com.limelight.outside.GamesOutside;

import org.xmlpull.v1.XmlPullParserException;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.io.StringReader;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.Function;

/**
 * Writes one game entry file per host app into a frontend's ROMs folder and, when given the
 * ES-DE folder, registers our system there and copies cached cover art.
 *
 * Both folders come from the Storage Access Framework, so no storage permission is needed.
 */
public final class FrontendExporter {
    private static final String ENTRY_MIME = "application/octet-stream";

    private final Context context;
    private final ContentResolver resolver;
    private final ComputerDetails computer;
    private CoverSource covers = new CoverSource() {
        @Override
        public File cover(NvApp app) {
            return cachedCover(app);
        }
    };

    interface CoverSource {
        File cover(NvApp app);
    }

    public FrontendExporter(Context context, ComputerDetails computer) {
        this.context = context.getApplicationContext();
        this.resolver = context.getContentResolver();
        this.computer = computer;
    }

    /** Apps from the cached host list, without the ones hidden in the app grid. */
    public List<NvApp> loadApps() {
        List<NvApp> apps = loadVisible();
        return apps != null ? apps : new ArrayList<>();
    }

    /** Null unless a nonempty catalogue was read. Hiding every game gives an empty list. */
    private List<NvApp> loadVisible() {
        if (!GamesOutside.canPublishShortcuts(computer)) return null;
        return cachedVisible(context, computer.uuid, computer.caps, null);
    }

    private static List<NvApp> cachedVisible(Context context, String hostUuid, HostCapabilities caps,
                                             Set<Integer> hiddenOverride) {
        List<NvApp> apps = new ArrayList<>();
        try {
            String raw = CacheHelper.readInputStreamToString(
                    CacheHelper.openCacheFileForInput(context.getCacheDir(), "applist", hostUuid));
            if (raw.isEmpty()) return null;
            List<NvApp> listed = NvHTTP.getAppListByReader(new StringReader(raw), caps);
            if (listed.isEmpty()) return null;
            Set<Integer> hidden = hiddenOverride;
            if (hidden == null) {
                // An export follows a changed list, maybe before anything else saw a hidden game's new app id.
                HiddenStore.Listing games = new HiddenStore.Listing();
                for (NvApp app : listed) {
                    games.add(app.getAppUuid(), app.getAppId());
                }
                hidden = new HiddenStore.Preferences(context).following(hostUuid, games.games());
            }
            for (NvApp app : listed) {
                if (!hidden.contains(app.getAppId())) {
                    apps.add(app);
                }
            }
        } catch (IOException | XmlPullParserException e) {
            LimeLog.info("No cached app list for frontend export: " + e.getMessage());
            return null;
        }
        return apps;
    }

    /** Whether the cached list gives a selection to verify a pending 8.1.6 export. */
    static boolean canCheckLegacy(Context context, String hostUuid) {
        if (context == null || hostUuid == null) return false;
        List<NvApp> visible = cachedVisible(context, hostUuid, HostCapabilities.UNKNOWN, null);
        return visible != null && (!visible.isEmpty() || FrontendExportStore.onlyFavourites(context, hostUuid));
    }

    public static final class Selection {
        public final List<NvApp> apps;
        public final int error;
        // Verify old shortcuts against the games we actually filtered, even if the PC cache changes.
        private final List<NvApp> visible;

        private Selection(List<NvApp> visible, List<NvApp> apps, int error) {
            this.visible = visible;
            this.apps = apps;
            this.error = error;
        }
    }

    /** Only a readable favourites selection may clear an existing export. */
    public Selection selection() {
        return selection(FrontendExportStore.onlyFavourites(context, computer.uuid));
    }

    /** Also used to preview this PC's selection before enabling the filter. */
    public Selection selection(boolean favourites) {
        List<NvApp> visible = loadVisible();
        if (visible == null || (!favourites && visible.isEmpty())) {
            return new Selection(null, null, R.string.frontend_export_no_apps);
        }
        List<NvApp> apps = favourites ? ConsoleRepository.starred(context, computer.uuid, visible) : visible;
        if (apps == null) return new Selection(null, null, R.string.frontend_favourites_unreadable);
        return new Selection(visible, apps, 0);
    }

    /** Fetches covers the app grid never loaded from the PC while exporting. */
    public void downloadMissingCovers(final String uniqueId) {
        final NetworkAssetLoader networkLoader = new NetworkAssetLoader(context, uniqueId);
        final DiskAssetLoader diskLoader = new DiskAssetLoader(context);
        covers = new CoverSource() {
            @Override
            public File cover(NvApp app) {
                File cached = cachedCover(app);
                if (cached.isFile() || ChosenPictures.isChosen(artKey(app))) return cached;
                CachedAppAssetLoader.LoaderTuple tuple = new CachedAppAssetLoader.LoaderTuple(computer, app);
                try (InputStream in = networkLoader.getBitmapStream(tuple)) {
                    if (in != null) diskLoader.populateCacheWithStream(tuple, in);
                } catch (IOException | RuntimeException e) {
                    // An offline PC only costs this export the cover; a later export fetches it.
                    LimeLog.warning("Unable to fetch cover for " + app.getAppName() + ": " + e.getMessage());
                }
                return cached;
            }
        };
    }

    /** The key of the cover the app shows here, which is the one its entry gets. */
    public String artKey(NvApp app) {
        return ChosenPictures.artKey(context, computer.uuid, app);
    }

    private File cachedCover(NvApp app) {
        return new DiskAssetLoader(context).getFile(computer.uuid, artKey(app));
    }

    /** A denial after selection is not a failure of the user's chosen folder. */
    static final class ShortcutsDeniedException extends IOException {
        ShortcutsDeniedException() {
            super("PC does not allow game shortcuts");
        }
    }

    // Only an entry we actually deleted can leave a cover for a later pass to finish.
    private static final String ENTRY_REMOVED = "\tremoved";

    // A worker can reuse this exporter for several launchers. Track changes for just one
    // destination through its last access check, including the one immediately before save.
    private boolean changed;
    private boolean mediaChanged;
    private Runnable onInterrupted;

    /** A poll can finish during a provider read, cover download or fingerprint calculation. */
    public void checkShortcutAccess() throws IOException {
        if (GamesOutside.canPublishShortcuts(computer)) return;
        if (changed && onInterrupted != null) onInterrupted.run();
        throw new ShortcutsDeniedException();
    }

    /** Returns the number of entries written. Either tree may be null except the ROMs one. */
    public int export(List<NvApp> apps, Uri romsTree, Uri esdeTree) throws IOException {
        return export(apps, romsTree, esdeTree, new HashMap<String, String>());
    }

    public int export(List<NvApp> apps, Uri romsTree, Uri esdeTree, Map<String, String> ownCovers)
            throws IOException {
        return export(new Selection(apps, apps, 0), romsTree, esdeTree, ownCovers, null);
    }

    /**
     * Makes the folder match the PC's games: entries this export wrote for this PC's games that
     * are gone or hidden are removed with their covers. {@code ownCovers} records the covers
     * Nightjar wrote (file name to asset key, size, timestamp and SHA-256 digest); only a cover still exactly as
     * written is replaced when the art changes or removed, and the record is updated in place.
     * Covers the user placed or changed are never touched.
     */
    public int export(Selection selection, Uri romsTree, Uri esdeTree, Map<String, String> ownCovers,
                      FrontendExportStore store) throws IOException {
        changed = mediaChanged = false;
        onInterrupted = store == null ? null : () -> store.interrupted(romsTree, esdeTree, ownCovers, mediaChanged);
        checkShortcutAccess();
        List<NvApp> apps = selection.apps;
        String previous = store == null ? null : store.legacyFingerprint(romsTree, esdeTree);
        Uri romsRoot = treeRoot(romsTree);
        Uri systemDir = directory(romsTree, romsRoot, FrontendEntry.ES_SYSTEM_NAME);
        // A provider can list both Game.art and game.ART. Check each before choosing new names.
        Map<String, Uri> existing = listChildren(romsTree, systemDir);
        Map<String, Map<String, String>> entries = new TreeMap<>();
        Map<String, String> exported = new HashMap<>();
        Map<String, String> legacy = new HashMap<>();
        for (Map.Entry<String, Uri> child : existing.entrySet()) {
            String name = child.getKey();
            if (isEntryName(name)) {
                String raw = readEntry(child.getValue());
                Map<String, String> values = parseEntry(raw);
                if (values != null) {
                    entries.put(name, values);
                    if (previous != null && "1".equals(values.get(FrontendEntry.KEY_EXPORTED))) {
                        legacy.put(name, raw);
                    } else if (FrontendEntry.writtenByExport(raw, values)) {
                        exported.put(name, raw);
                    }
                }
            }
        }
        List<NvApp> legacyVisible = selection.visible;
        Function<NvApp, String> legacyArt = this::artKey;
        FrontendExportStore.LegacyState saved = previous == null || store == null ? null : store.legacyState();
        if (saved != null) {
            if (saved.hidden != null) {
                List<NvApp> oldVisible = cachedVisible(context, computer.uuid, computer.caps, saved.hidden);
                if (oldVisible != null) legacyVisible = oldVisible;
            }
            if (!saved.art.isEmpty()) {
                legacyArt = app -> {
                    String old = saved.art.get(app.getAppId());
                    if (old == null) return artKey(app);
                    return old.isEmpty() ? app.getAssetCacheKey() : old;
                };
            }
        }
        for (String name : legacyEntries(previous, legacyVisible, entries, legacy, legacyArt)) {
            exported.put(name, legacy.get(name));
        }

        Uri coversDir = null;
        Map<String, Uri> existingCovers = new HashMap<>();
        if (esdeTree != null) {
            registerEsDeSystem(esdeTree);
            Uri esdeRoot = treeRoot(esdeTree);
            Uri media = directory(esdeTree, esdeRoot, "downloaded_media");
            Uri systemMedia = directory(esdeTree, media, FrontendEntry.ES_SYSTEM_NAME);
            coversDir = directory(esdeTree, systemMedia, "covers");
            existingCovers = listChildren(esdeTree, coversDir);
            ownCovers.keySet().retainAll(existingCovers.keySet());
        }

        // Gone first, so a new game may take a removed game's file name.
        Set<String> occupied = new TreeSet<>(String.CASE_INSENSITIVE_ORDER);
        boolean sameFolders = store != null && store.sameFolders(romsTree, esdeTree);
        for (String gone : staleEntries(entries, exported.keySet(), apps)) {
            String name = baseName(gone) + ".png";
            Uri cover = existingCovers.get(name);
            String record = ownCovers.get(name);
            // A denial while checking the cover must spare the entry too. Deleting the entry
            // can itself block, so verify a removable cover again in case it was edited meanwhile.
            boolean ours = stillAsWritten(record, cover);
            // The cover read can take a long time. Check the exact shortcut again at the delete.
            if (!exported.get(gone).equals(readEntry(existing.get(gone)))) continue;
            delete(existing.remove(gone));
            entries.remove(gone);
            occupied.remove(gone);
            if (ours) {
                // A writer can recreate the shortcut inside deleteDocument. SAF cannot make
                // this listing, the final cover read and the cover deletion atomic.
                occupied.addAll(listChildren(romsTree, systemDir).keySet());
                if (!occupied.contains(gone) && stillAsWritten(record, cover)) {
                    if (sameFolders) ownCovers.put(name, record + ENTRY_REMOVED);
                    delete(existingCovers.remove(name));
                    mediaChanged = true;
                }
            }
            if (coversDir != null) ownCovers.remove(name);
        }

        occupied.addAll(existing.keySet());
        int written = 0;
        for (NvApp app : apps) {
            String fileName = entryFileName(app, occupied, entries, exported.keySet());
            String base = baseName(fileName);
            String contents = FrontendEntry.serializeExport(computer.uuid, computer.name,
                    app.getAppUuid(), app.getAppName(), app.getAppId());
            Map<String, String> values = FrontendEntry.parse(new StringReader(contents));
            Uri entry = existing.get(fileName);
            if (entry == null) {
                entry = createText(systemDir, ENTRY_MIME, fileName, contents);
                existing.put(fileName, entry);
                occupied.add(fileName);
                entries.put(fileName, values);
                exported.put(fileName, contents);
                written++;
            } else if (exported.containsKey(fileName)) {
                if (!values.equals(entries.get(fileName))) {
                    if (!exported.get(fileName).equals(readEntry(entry))) continue;
                    writeText(entry, contents);
                    exported.put(fileName, contents);
                }
                entries.put(fileName, values);
                written++;
            }

            if (coversDir != null) {
                String name = base + ".png";
                String key = artKey(app);
                Uri current = existingCovers.get(name);
                String record = ownCovers.get(name);
                if (current != null) {
                    if (record != null && record.endsWith(ENTRY_REMOVED)) {
                        if (!exported.containsKey(fileName)) continue;
                        record = record.substring(0, record.length() - ENTRY_REMOVED.length());
                        ownCovers.put(name, record);
                    }
                    if (record == null || record.startsWith(key + "\t")) continue;
                    if (!stillAsWritten(record, current)) {
                        ownCovers.remove(name);
                        continue;
                    }
                    if (ChosenPictures.isOwnTile(key)) {
                        delete(existingCovers.remove(name));
                        mediaChanged = true;
                        ownCovers.remove(name);
                        continue;
                    }
                }
                MessageDigest digest = FrontendEntry.sha256();
                Uri cover = copyCover(app, coversDir, name, current, record, digest);
                if (cover != null) {
                    mediaChanged = true;
                    existingCovers.put(name, cover);
                    String stamp = coverStamp(cover);
                    if (stamp == null) ownCovers.remove(name);
                    else ownCovers.put(name, key + "\t" + stamp + "\t" + FrontendEntry.hex(digest.digest()));
                }
            }
        }
        // Protect replacement shortcuts, even handwritten ones, and any changed picture.
        // Only a pending deletion needs a fresh listing after the writes above.
        boolean listedAgain = false;
        Iterator<Map.Entry<String, String>> records = ownCovers.entrySet().iterator();
        while (records.hasNext()) {
            Map.Entry<String, String> pending = records.next();
            String name = pending.getKey();
            String record = pending.getValue();
            if (!record.endsWith(ENTRY_REMOVED) || !name.endsWith(".png")) continue;
            if (sameFolders) {
                if (!listedAgain) {
                    occupied.addAll(listChildren(romsTree, systemDir).keySet());
                    listedAgain = true;
                }
                String entry = name.substring(0, name.length() - ".png".length()) + FrontendEntry.EXTENSION;
                Uri cover = existingCovers.get(name);
                if (!occupied.contains(entry)
                        && stillAsWritten(record.substring(0, record.length() - ENTRY_REMOVED.length()), cover)) {
                    delete(cover);
                    mediaChanged = true;
                }
            }
            records.remove();
        }
        checkShortcutAccess();
        return written;
    }

    /** 8.1.6 saved a fingerprint of all visible games. Verify that catalogue first, then
     * reconstruct its entries from the PC, never from fields read back from the files. */
    private Set<String> legacyEntries(String previous, List<NvApp> visible,
                                      Map<String, Map<String, String>> entries, Map<String, String> legacy,
                                      Function<NvApp, String> artKey) {
        if (previous == null || legacy.isEmpty()
                || !previous.equals(FrontendSync.fingerprint(computer.name, visible, artKey))) {
            return Collections.emptySet();
        }
        // 8.1.6 kept filenames across renames. Count competing targets as ShortcutTrampoline
        // resolves them. These matches can only veto ownership, never establish it.
        Map<String, Integer> byUuid = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        Map<Integer, Integer> byId = new HashMap<>();
        Set<String> byTitleOnly = new HashSet<>();
        for (String name : legacy.keySet()) {
            Map<String, String> entry = entries.get(name);
            String host = entry.get(FrontendEntry.KEY_HOST_UUID);
            boolean samePc = host != null ? computer.uuid.equalsIgnoreCase(host)
                    : entry.get(FrontendEntry.KEY_HOST_NAME).equals(computer.name);
            if (!samePc) continue;
            String uuid = entry.get(FrontendEntry.KEY_APP_UUID);
            if (uuid != null) {
                byUuid.merge(uuid, 1, Integer::sum);
                continue;
            }
            String id = entry.get(FrontendEntry.KEY_APP_ID);
            if (id != null) {
                try {
                    byId.merge(Integer.parseInt(id), 1, Integer::sum);
                    continue;
                } catch (NumberFormatException ignored) {
                    // An invalid ID cannot launch, but still protect a matching title.
                }
            }
            String title = entry.get(FrontendEntry.KEY_APP_NAME);
            if (title != null) byTitleOnly.add(title);
        }
        // 8.1.6 didn't record which file won a name collision. Only a unique, unsuffixed
        // name can identify the original. A title can itself look like another game's suffix.
        Map<String, NvApp> byName = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        Set<String> alternatives = new TreeSet<>(String.CASE_INSENSITIVE_ORDER);
        for (NvApp app : visible) {
            String base = FrontendEntry.fileBaseName(app.getAppName());
            byName.put(base, byName.containsKey(base) ? null : app);
            String alternative = hostFileBase(app);
            if (!base.equalsIgnoreCase(alternative)) alternatives.add(alternative);
        }
        Set<String> verified = new HashSet<>();
        for (Map.Entry<String, NvApp> candidate : byName.entrySet()) {
            NvApp app = candidate.getValue();
            String base = candidate.getKey();
            if (app == null || app.getAppId() <= 0 || alternatives.contains(base)) continue;
            if (base.endsWith(")") && alternatives.contains(base.replaceFirst(" \\([0-9]+\\)$", ""))) continue;
            int matches = byUuid.getOrDefault(app.getAppUuid(), 0) + byId.getOrDefault(app.getAppId(), 0);
            if (matches != 1 || byTitleOnly.contains(app.getAppName())) continue;
            String original = FrontendEntry.serialize(computer.uuid, computer.name, app.getAppUuid(),
                    app.getAppName(), app.getAppId()) + "[" + FrontendEntry.KEY_EXPORTED + "] 1\n";
            String expected = base + FrontendEntry.EXTENSION;
            if (original.equals(legacy.get(expected))) verified.add(expected);
        }
        return verified;
    }

    private String coverStamp(Uri cover) {
        try (Cursor cursor = resolver.query(cover,
                new String[] {Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0) && !cursor.isNull(1)
                    && cursor.getLong(0) >= 0 && cursor.getLong(1) > 0) {
                return cursor.getLong(0) + "\t" + cursor.getLong(1);
            }
        } catch (RuntimeException e) {
            LimeLog.warning("Unable to read cover details: " + e.getMessage());
        }
        return null;
    }

    /** Check content just before a destructive operation. Legacy size/time records
     * and providers that cannot return the bytes give no permission to change a cover. */
    private boolean stillAsWritten(String record, Uri cover) {
        if (record == null || cover == null) return false;
        String[] parts = record.split("\t", -1);
        if (parts.length != 4 || !(parts[1] + "\t" + parts[2]).equals(coverStamp(cover))) return false;
        try (InputStream in = resolver.openInputStream(cover)) {
            if (in == null) return false;
            MessageDigest digest = FrontendEntry.sha256();
            byte[] buffer = new byte[16384];
            int count;
            while ((count = in.read(buffer)) != -1) digest.update(buffer, 0, count);
            return parts[3].equals(FrontendEntry.hex(digest.digest()));
        } catch (IOException | RuntimeException e) {
            return false;
        }
    }

    /** This PC's entries the export wrote that match none of its current games: they are stale. */
    private List<String> staleEntries(Map<String, Map<String, String>> entries, Set<String> exported,
                                      List<NvApp> apps) {
        List<String> stale = new ArrayList<>();
        for (Map.Entry<String, Map<String, String>> entry : entries.entrySet()) {
            if (!exported.contains(entry.getKey())) continue;
            if (!computer.uuid.equalsIgnoreCase(entry.getValue().get(FrontendEntry.KEY_HOST_UUID))) continue;
            boolean current = false;
            for (NvApp app : apps) {
                if (FrontendEntry.matchesApp(entry.getValue(), computer.uuid, app.getAppUuid(), app.getAppId())) {
                    current = true;
                    break;
                }
            }
            if (!current) stale.add(entry.getKey());
        }
        return stale;
    }

    private static boolean isEntryName(String name) {
        String extension = FrontendEntry.EXTENSION;
        return name.regionMatches(true, name.length() - extension.length(), extension, 0, extension.length());
    }

    private static String baseName(String entryFileName) {
        return entryFileName.substring(0, entryFileName.length() - FrontendEntry.EXTENSION.length());
    }

    private void delete(Uri document) throws IOException {
        if (document == null) return;
        checkShortcutAccess();
        try {
            if (!DocumentsContract.deleteDocument(resolver, document)) {
                throw new IOException("Unable to remove " + document);
            }
            changed = true;
        } catch (RuntimeException e) {
            throw new IOException("Unable to remove " + document, e);
        }
    }

    private String hostFileBase(NvApp app) {
        return FrontendEntry.fileBaseName(app.getAppName() + " (" + computer.name + ")");
    }

    /** Prefer our own file. A handwritten shortcut still prevents creating a duplicate. */
    private String entryFileName(NvApp app, Set<String> occupied,
                                 Map<String, Map<String, String>> entries, Set<String> exported) {
        String fallback = null;
        for (Map.Entry<String, Map<String, String>> entry : entries.entrySet()) {
            if (!FrontendEntry.matchesApp(entry.getValue(), computer.uuid, app.getAppUuid(), app.getAppId())) continue;
            if (exported.contains(entry.getKey())) return entry.getKey();
            if (fallback == null) fallback = entry.getKey();
        }
        if (fallback != null) return fallback;
        String base = FrontendEntry.fileBaseName(app.getAppName());
        String hostBase = hostFileBase(app);
        for (int suffix = 1; ; suffix++) {
            if (!occupied.contains(base + FrontendEntry.EXTENSION)) {
                return base + FrontendEntry.EXTENSION;
            }
            base = suffix == 1 ? hostBase : hostBase + " (" + suffix + ")";
        }
    }

    /** Oversized files are foreign. A failed read must abort the scan before any cleanup. */
    private String readEntry(Uri entry) throws IOException {
        try (InputStream in = resolver.openInputStream(entry)) {
            if (in == null) {
                throw new IOException("Unable to read launcher entry");
            }
            InputStreamReader reader = new InputStreamReader(in, StandardCharsets.UTF_8);
            StringBuilder text = new StringBuilder();
            char[] buffer = new char[4096];
            int count;
            while ((count = reader.read(buffer)) != -1) {
                text.append(buffer, 0, count);
                if (text.length() > FrontendEntry.MAX_CHARS) return null;
            }
            return text.toString();
        }
    }

    private static Map<String, String> parseEntry(String raw) {
        if (raw == null) return null;
        try {
            return FrontendEntry.parse(new StringReader(raw));
        } catch (IOException e) {
            return null;
        }
    }

    private void registerEsDeSystem(Uri esdeTree) throws IOException {
        Uri custom = directory(esdeTree, treeRoot(esdeTree), "custom_systems");
        Map<String, Uri> files = listChildren(esdeTree, custom);
        mergeXml(custom, files, "es_systems.xml", new XmlMerge() {
            @Override
            public String merge(String existing) {
                return FrontendEntry.mergeEsSystems(existing, BuildConfig.BRAND_NAME);
            }
        });
        mergeXml(custom, files, "es_find_rules.xml", new XmlMerge() {
            @Override
            public String merge(String existing) {
                return FrontendEntry.mergeEsFindRules(existing, context.getPackageName());
            }
        });
    }

    private interface XmlMerge {
        String merge(String existing);
    }

    private void mergeXml(Uri dir, Map<String, Uri> files, String name, XmlMerge merge) throws IOException {
        Uri file = files.get(name);
        String existing = file == null ? null : readXml(file);
        String contents = merge.merge(existing);
        if (file == null) {
            createText(dir, "text/xml", name, contents);
        } else if (!contents.equals(existing.replace("\r\n", "\n"))) {
            if (!existing.equals(readXml(file))) throw new IOException(name + " changed during export");
            writeText(file, contents);
        }
    }

    private String readXml(Uri file) throws IOException {
        try (InputStream in = resolver.openInputStream(file)) {
            if (in == null) throw new IOException("Unable to read " + file);
            return CacheHelper.readInputStreamToString(in);
        }
    }

    /** True when every game with an app id has a cached cover or placeholder on disk. */
    boolean hasAllCachedCovers(List<NvApp> apps) {
        for (NvApp app : apps) {
            if (app.getAppId() > 0 && !cachedCover(app).isFile() && !ChosenPictures.isOwnTile(artKey(app))) {
                return false;
            }
        }
        return true;
    }

    /** Writes the cover into {@code existing} when given (one of ours whose art changed), else a new file. */
    private Uri copyCover(NvApp app, Uri coversDir, String name, Uri existing, String record,
                          MessageDigest digest) throws IOException {
        checkShortcutAccess();
        File cached = covers.cover(app);
        // The host's grey placeholder is no cover: the frontend shows its own title card instead.
        if (cached == null || !cached.isFile() || com.limelight.grid.assets.PlaceholderArt.matches(cached)) {
            return null;
        }
        Uri created = null;
        Uri target = existing;
        try (InputStream in = new FileInputStream(cached)) {
            if (target == null) target = created = createEmpty(coversDir, "image/png", name);
            else if (!stillAsWritten(record, existing)) return null;
            try (OutputStream out = overwrite(target)) {
                byte[] buffer = new byte[16384];
                int count;
                while ((count = in.read(buffer)) != -1) {
                    out.write(buffer, 0, count);
                    digest.update(buffer, 0, count);
                }
            }
        } catch (IOException | SecurityException e) {
            if (created != null) deleteIncomplete(created);
            if (e instanceof ShortcutsDeniedException) throw (ShortcutsDeniedException) e;
            LimeLog.warning("Unable to copy cover for " + app.getAppName() + ": " + e.getMessage());
            return null;
        }
        return target;
    }

    private Uri createText(Uri parent, String mime, String name, String contents) throws IOException {
        Uri created = createEmpty(parent, mime, name);
        try {
            writeText(created, contents);
            return created;
        } catch (IOException | RuntimeException failure) {
            deleteIncomplete(created);
            throw failure;
        }
    }

    private Uri createEmpty(Uri parent, String mime, String name) throws IOException {
        Uri created = create(parent, mime, name);
        if (!empty(created)) {
            checkShortcutAccess();
            throw new IOException("New document already contains data: " + name);
        }
        return created;
    }

    private boolean empty(Uri document) throws IOException {
        try (InputStream in = resolver.openInputStream(document)) {
            return in != null && in.read() == -1;
        }
    }

    /** A file we just created may already have been filled by another writer. */
    private void deleteIncomplete(Uri document) {
        try {
            if (empty(document) && !DocumentsContract.deleteDocument(resolver, document)) {
                LimeLog.warning("Unable to remove incomplete frontend document");
            }
        } catch (IOException | RuntimeException failure) {
            LimeLog.warning("Unable to remove incomplete frontend document: " + failure.getMessage());
        }
    }

    // Opening with "wt" can truncate immediately. Check first, then finish the opened write.
    private OutputStream overwrite(Uri file) throws IOException {
        checkShortcutAccess();
        OutputStream out = resolver.openOutputStream(file, "wt");
        if (out == null) throw new IOException("Unable to write " + file);
        changed = true;
        return out;
    }

    private void writeText(Uri file, String text) throws IOException {
        try (OutputStream out = overwrite(file)) {
            out.write(text.getBytes(StandardCharsets.UTF_8));
        }
    }

    private static Uri treeRoot(Uri tree) {
        return DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree));
    }

    private Uri directory(Uri tree, Uri parent, String name) throws IOException {
        Uri dir = listChildren(tree, parent).get(name);
        return dir != null ? dir : create(parent, Document.MIME_TYPE_DIR, name);
    }

    private Uri create(Uri parent, String mime, String name) throws IOException {
        checkShortcutAccess();
        Uri created = DocumentsContract.createDocument(resolver, parent, mime, name);
        if (created == null) {
            throw new IOException("Unable to create " + name);
        }
        return created;
    }

    private Map<String, Uri> listChildren(Uri tree, Uri parent) throws IOException {
        Map<String, Uri> children = new HashMap<>();
        Uri query = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getDocumentId(parent));
        try (Cursor cursor = resolver.query(query, new String[]{
                Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME}, null, null, null)) {
            if (cursor == null) {
                throw new IOException("Unable to list folder");
            }
            Bundle extras = cursor.getExtras();
            if (extras.getBoolean(DocumentsContract.EXTRA_LOADING) || extras.containsKey(DocumentsContract.EXTRA_ERROR)) {
                throw new IOException("Incomplete folder listing");
            }
            while (cursor.moveToNext()) {
                String name = cursor.getString(1);
                Uri document = DocumentsContract.buildDocumentUriUsingTree(tree, cursor.getString(0));
                if (children.put(name, document) != null && isEntryName(name)) {
                    throw new IOException("Multiple launcher entries have the same file name");
                }
            }
        }
        return children;
    }
}
