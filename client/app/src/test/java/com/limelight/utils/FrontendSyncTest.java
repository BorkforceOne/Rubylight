package com.limelight.utils;

import android.app.Application;
import android.content.ContentResolver;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.pm.ProviderInfo;
import android.net.Uri;
import android.os.Bundle;
import android.provider.DocumentsContract;

import com.limelight.AppView;
import com.limelight.grid.assets.ChosenPictures;
import com.limelight.nativeapi.ConsoleRepository;
import com.limelight.nativeapi.ConsoleSnapshot;
import com.limelight.nativeapi.HiddenStore;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.http.NvApp;
import com.limelight.nvstream.http.PairingManager;
import com.limelight.outside.GamesOutside;

import org.junit.Before;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.shadows.ShadowContentResolver;
import org.robolectric.util.ReflectionHelpers;

import java.io.File;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.Map;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.*;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 25, application = Application.class)
public class FrontendSyncTest {
    private static final String AUTHORITY = "com.limelight.test.documents";
    private static final int ACCESS = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
    @Rule public TemporaryFolder temporary = new TemporaryFolder();
    private Context context;
    private ComputerDetails computer;
    private Uri romsTree;
    private Uri esdeTree;
    private FrontendExportStore store;
    private FrontendExporterTest.TestDocuments provider;

    @Before
    public void setup() throws Exception {
        context = RuntimeEnvironment.getApplication();
        provider = new FrontendExporterTest.TestDocuments();
        provider.root = temporary.getRoot();
        ProviderInfo info = new ProviderInfo();
        info.authority = AUTHORITY;
        info.exported = true;
        info.grantUriPermissions = true;
        info.readPermission = "android.permission.MANAGE_DOCUMENTS";
        info.writePermission = "android.permission.MANAGE_DOCUMENTS";
        provider.attachInfo(context, info);
        ShadowContentResolver.registerProviderInternal(AUTHORITY, provider);
        temporary.newFolder("roms", "butterpollo");
        temporary.newFolder("esde");
        romsTree = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "roms");
        esdeTree = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "esde");
        context.getContentResolver().takePersistableUriPermission(romsTree, ACCESS);
        context.getContentResolver().takePersistableUriPermission(esdeTree, ACCESS);
        computer = new ComputerDetails();
        computer.uuid = "host";
        computer.name = "PC";
        store = new FrontendExportStore(context, computer.uuid, FrontendLauncher.ES_DE);
    }

    private File file(String relative) {
        return new File(temporary.getRoot(), relative);
    }

    private void hostGames(String... games) throws Exception {
        StringBuilder xml = new StringBuilder("<root status_code=\"200\">");
        for (int i = 0; i < games.length; i++) {
            xml.append("<App><AppTitle>").append(games[i]).append("</AppTitle><ID>").append(i + 1).append("</ID></App>");
        }
        xml.append("</root>");
        try (OutputStream out = CacheHelper.openCacheFileForOutput(context.getCacheDir(), "applist", computer.uuid)) {
            out.write(xml.toString().getBytes(StandardCharsets.UTF_8));
        }
    }

    private void hostGamesWithIds(String... idsAndTitles) throws Exception {
        StringBuilder xml = new StringBuilder("<root status_code=\"200\">");
        for (int i = 0; i < idsAndTitles.length; i += 2) {
            xml.append("<App><AppTitle>").append(idsAndTitles[i + 1]).append("</AppTitle><ID>")
                    .append(idsAndTitles[i]).append("</ID></App>");
        }
        xml.append("</root>");
        try (OutputStream out = CacheHelper.openCacheFileForOutput(context.getCacheDir(), "applist", computer.uuid)) {
            out.write(xml.toString().getBytes(StandardCharsets.UTF_8));
        }
    }

    private void hostRenumberedGames() throws Exception {
        String xml = "<root status_code=\"200\">"
                + "<App><AppTitle>Alpha</AppTitle><ID>7</ID><UUID>alpha</UUID></App>"
                + "<App><AppTitle>Beta</AppTitle><ID>1</ID><UUID>beta</UUID></App></root>";
        try (OutputStream out = CacheHelper.openCacheFileForOutput(context.getCacheDir(), "applist", computer.uuid)) {
            out.write(xml.getBytes(StandardCharsets.UTF_8));
        }
    }

    /** An export comes right after the list changes, before Home has followed the new ids. */
    @org.junit.Test
    public void aHiddenGameTheHostRenumberedStaysOutOfTheExport() throws Exception {
        new com.limelight.nativeapi.HiddenStore.Preferences(context).set(computer.uuid, 1, "alpha", true);
        hostRenumberedGames();

        java.util.List<NvApp> apps = new FrontendExporter(context, computer).loadApps();

        org.junit.Assert.assertEquals(1, apps.size());
        org.junit.Assert.assertEquals("Beta", apps.get(0).getAppName());
        org.junit.Assert.assertEquals(java.util.Collections.singleton(7),
                new com.limelight.nativeapi.HiddenStore.Preferences(context).of(computer.uuid));
    }

    private void cover(int appId, byte value) throws Exception {
        File cover = CacheHelper.openPath(true, context.getCacheDir(), "boxart", computer.uuid, appId + ".png");
        Files.write(cover.toPath(), new byte[] {value});
    }

    private java.util.List<FrontendLauncher> sync() {
        return FrontendSync.sync(context, computer, new FrontendExporter(context, computer));
    }

    /** The export by hand that turns syncing on. */
    private void exported() throws Exception {
        FrontendExporter exporter = new FrontendExporter(context, computer);
        FrontendExporter.Selection selection = exporter.selection();
        java.util.Map<String, String> covers = store.covers(esdeTree);
        exporter.export(selection, romsTree, esdeTree, covers, store);
        store.save(romsTree, esdeTree, FrontendSync.fingerprint(computer.name, selection.apps, exporter::artKey), covers);
    }

    private String[] entries() {
        String[] names = file("roms/butterpollo").list();
        Arrays.sort(names);
        return names;
    }

    @Test
    public void aDenialAfterSelectionLeavesThePreviousExportAndItsFolderIntact() throws Exception {
        hostGames("Game", "Racing");
        cover(2, (byte) 7);
        exported();
        String previous = store.fingerprint();
        String racing = Files.readString(file("roms/butterpollo/Racing.art").toPath());
        File picture = file("esde/downloaded_media/butterpollo/covers/Racing.png");
        hostGames("Game");
        FrontendExporter exporter = new FrontendExporter(context, computer);
        FrontendExporter.Selection selection = exporter.selection();
        assertEquals(1, selection.apps.size());
        ComputerDetails reply = new ComputerDetails(computer);
        reply.state = ComputerDetails.State.ONLINE;
        reply.pairState = PairingManager.PairState.PAIRED;
        reply.permission = ComputerDetails.PERMISSION_VIEW;
        try {
            // The PC answers while sync checks the folder grant, after selecting the new list.
            Context duringSync = new ContextWrapper(context) {
                @Override public ContentResolver getContentResolver() {
                    GamesOutside.hostAnswered(reply);
                    return super.getContentResolver();
                }
            };
            assertTrue(FrontendSync.sync(duringSync, computer, exporter).isEmpty());
            assertNull(exporter.selection().apps);
            assertThrows(FrontendExporter.ShortcutsDeniedException.class, () ->
                    exporter.export(selection, romsTree, esdeTree, store.covers(esdeTree), store));

            // This time the denial arrives inside export, while the provider reads existing entries.
            reply.permission = -1;
            GamesOutside.hostAnswered(reply);
            reply.permission = ComputerDetails.PERMISSION_VIEW;
            provider.beforeReadOnce = () -> GamesOutside.hostAnswered(reply);
            assertTrue(sync().isEmpty());
            assertNull(provider.beforeReadOnce);
            assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
            assertEquals(racing, Files.readString(file("roms/butterpollo/Racing.art").toPath()));
            assertArrayEquals(new byte[] {7}, Files.readAllBytes(picture.toPath()));
            assertTrue(store.sameFolders(romsTree, esdeTree));
            assertEquals(previous, store.fingerprint());
            assertTrue("No files changed during the denied scan", store.isCurrent(previous));
            assertFalse(store.failed());

            reply.permission = -1;
            GamesOutside.hostAnswered(reply);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art"}, entries());
            assertFalse(picture.exists());
        } finally {
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    private void answer(int permission) {
        ComputerDetails reply = new ComputerDetails(computer);
        reply.state = ComputerDetails.State.ONLINE;
        reply.pairState = PairingManager.PairState.PAIRED;
        reply.permission = permission;
        GamesOutside.hostAnswered(reply);
    }

    private File interruptRemoval() throws Exception {
        hostGames("Game", "Racing");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        exported();
        provider.afterDelete = id -> {
            if (id.endsWith("/Racing.art")) answer(ComputerDetails.PERMISSION_VIEW | ComputerDetails.PERMISSION_LIST);
        };
        hostGames("Game");
        assertTrue(sync().isEmpty());
        assertFalse(file("roms/butterpollo/Racing.art").exists());
        assertFalse(GamesOutside.canPublishShortcuts(computer));
        assertTrue(FrontendExportStore.needsRetry(context, computer.uuid));
        assertFalse(store.failed());
        File picture = file("esde/downloaded_media/butterpollo/covers/Racing.png");
        assertTrue(picture.exists());
        return picture;
    }

    @Test
    public void restoringPlayAloneFinishesAnInterruptedRemovalOnceEvenAfterRestart() throws Exception {
        Map<String, ScheduledFuture<?>> pending = ReflectionHelpers.getStaticField(FrontendSync.class, "PENDING");
        try {
            for (boolean restart : new boolean[] {false, true}) {
                File picture = interruptRemoval();
                if (restart) {
                    GamesOutside.forgetHost(computer.uuid);
                    store = new FrontendExportStore(context, computer.uuid, FrontendLauncher.ES_DE);
                }
                ComputerDetails live = new ComputerDetails(computer);
                live.state = ComputerDetails.State.ONLINE;
                live.permission = restart ? -1 : ComputerDetails.PERMISSION_LAUNCH | ComputerDetails.PERMISSION_LIST;
                live.pairState = PairingManager.PairState.PAIRED;
                ScheduledFuture<?> retry;
                synchronized (pending) {
                    assertNull(pending.get(computer.uuid));
                    GamesOutside.hostAnswered(context, live);
                    retry = pending.get(computer.uuid);
                    assertNotNull(retry);
                    GamesOutside.hostAnswered(context, live);
                    assertSame(retry, pending.get(computer.uuid));
                }
                retry.get(20, TimeUnit.SECONDS);
                assertFalse(picture.exists());
                assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));
                assertTrue(store.isCurrent(store.fingerprint()));
                assertArrayEquals(new String[] {"Game.art"}, entries());
            }
        } finally {
            synchronized (pending) {
                ScheduledFuture<?> leftover = pending.remove(computer.uuid);
                if (leftover != null) leftover.cancel(false);
            }
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void aShortcutRecreatedDuringDeletionKeepsItsCover() throws Exception {
        hostGames("Game", "Racing");
        cover(2, (byte) 2);
        exported();
        File entry = file("roms/butterpollo/Racing.art");
        provider.afterDelete = id -> {
            if (id.endsWith("/Racing.art")) {
                try {
                    Files.writeString(entry.toPath(), "another shortcut");
                } catch (java.io.IOException e) {
                    throw new AssertionError(e);
                }
            }
        };
        hostGames("Game");
        assertTrue(sync().isEmpty());
        assertEquals("another shortcut", Files.readString(entry.toPath()));
        File picture = file("esde/downloaded_media/butterpollo/covers/Racing.png");
        assertArrayEquals(new byte[] {2}, Files.readAllBytes(picture.toPath()));
        assertFalse(store.covers(esdeTree).containsKey("Racing.png"));
    }

    @Test
    public void anEditedCoverOrARecreatedShortcutPreventsDeferredRemoval() throws Exception {
        try {
            File picture = interruptRemoval();
            Files.writeString(picture.toPath(), "my replacement");
            answer(-1);
            assertTrue(sync().isEmpty());
            assertEquals("my replacement", Files.readString(picture.toPath()));

            Files.delete(picture.toPath());
            picture = interruptRemoval();
            Files.writeString(file("roms/butterpollo/racing.ART").toPath(), "another shortcut");
            answer(-1);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new byte[] {2}, Files.readAllBytes(picture.toPath()));
            assertFalse(store.covers(esdeTree).containsKey("Racing.png"));
        } finally {
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void aDifferentRomsTreeCanInterruptAfterReplacingASharedCover() throws Exception {
        hostGames("Game");
        cover(1, (byte) 1);
        exported();
        String original = store.fingerprint();
        Uri other = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "other-roms");
        temporary.newFolder("other-roms", "butterpollo");
        hostGames("Game", "Late");
        FrontendExporter exporter = new FrontendExporter(context, computer);
        FrontendExporter.Selection selection = exporter.selection();
        NvApp game = selection.apps.get(0);
        game.setArtVersion("2");
        String key = exporter.artKey(game);
        Files.write(CacheHelper.openPath(true, context.getCacheDir(), "boxart", computer.uuid, key + ".png").toPath(),
                new byte[] {9});
        provider.afterCreate = id -> {
            if (id.endsWith("/Late.art")) answer(ComputerDetails.PERMISSION_VIEW);
        };
        try {
            assertThrows(FrontendExporter.ShortcutsDeniedException.class, () ->
                    exporter.export(selection, other, esdeTree, store.covers(esdeTree), store));
            File picture = file("esde/downloaded_media/butterpollo/covers/Game.png");
            assertArrayEquals(new byte[] {9}, Files.readAllBytes(picture.toPath()));
            assertTrue(store.sameFolders(romsTree, esdeTree));
            assertEquals(original, store.fingerprint());
            assertFalse(store.isCurrent(original));
            assertTrue(store.covers(esdeTree).get("Game.png").startsWith(key + "\t"));

            hostGames("Game");
            answer(-1);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new byte[] {1}, Files.readAllBytes(picture.toPath()));
            assertTrue(store.isCurrent(original));
        } finally {
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void anInterruptedAdditionIsRepairedWhenTheOriginalCatalogueReturns() throws Exception {
        hostGames("Game");
        cover(1, (byte) 1);
        exported();
        String original = store.fingerprint();
        hostGames("Game", "Racing");
        cover(2, (byte) 2);
        provider.afterCreate = id -> {
            if (id.endsWith("/Racing.png")) answer(ComputerDetails.PERMISSION_VIEW);
        };
        try {
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
            assertFalse(file("esde/downloaded_media/butterpollo/covers/Racing.png").exists());
            assertFalse(store.failed());
            assertEquals(original, store.fingerprint());
            assertFalse(store.isCurrent(original));

            hostGames("Game");
            assertTrue(sync().isEmpty());
            assertTrue("Still denied", file("roms/butterpollo/Racing.art").exists());
            answer(-1);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art"}, entries());
            assertTrue(store.isCurrent(original));
            provider.beforeReadOnce = () -> fail("An ordinary unchanged sync should skip the folder");
            assertTrue(sync().isEmpty());
        } finally {
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void anInterruptionFollowsTheRomFolderWithoutMovingTheCoverRecords() {
        Uri other = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "other");
        store.save(romsTree, esdeTree, "original", Collections.singletonMap("Game.png", "original cover"));
        store.interrupted(other, esdeTree, Collections.emptyMap(), false);
        assertTrue(store.isCurrent("original"));

        store.interrupted(romsTree, other, Collections.singletonMap("Game.png", "other cover"), false);
        assertFalse(store.isCurrent("original"));
        assertTrue(store.sameFolders(romsTree, esdeTree));
        assertEquals("original cover", store.covers(esdeTree).get("Game.png"));
        store.forget();
        store.interrupted(romsTree, esdeTree, Collections.emptyMap(), false);
        assertFalse(context.getSharedPreferences(FrontendExportStore.PREFERENCES, Context.MODE_PRIVATE)
                .contains("host:ES_DE:interrupted"));
    }

    @Test
    public void anInterruptedManualUpgradeKeepsLegacyEvidenceAndOnlyReclaimsVerifiedFiles() throws Exception {
        hostGames("Game");
        legacyExport();
        String original = store.legacyFingerprint(romsTree, esdeTree);
        assertNotNull(original);
        File covers = temporary.newFolder("esde", "downloaded_media", "butterpollo", "covers");
        File mine = new File(covers, "Mine.png");
        Files.writeString(mine.toPath(), "my artwork");
        hostGames("Game", "Racing", "Edited", "Mine", "Other", "Late");
        for (int id = 1; id <= 3; id++) cover(id, (byte) id);
        provider.afterCreate = id -> {
            if (id.endsWith("/Late.art")) answer(ComputerDetails.PERMISSION_VIEW);
        };
        try {
            assertThrows(FrontendExporter.ShortcutsDeniedException.class, this::exported);
            assertEquals(original, store.legacyFingerprint(romsTree, esdeTree));
            File racing = new File(covers, "Racing.png");
            File edited = new File(covers, "Edited.png");
            assertTrue(racing.isFile());
            assertTrue(edited.isFile());
            Files.writeString(edited.toPath(), "changed by hand");
            File other = file("roms/butterpollo/Other.art");
            Files.writeString(other.toPath(), "my shortcut");

            hostGames("Game");
            answer(ComputerDetails.PERMISSION_LAUNCH);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art", "Other.art"}, entries());
            assertEquals("my shortcut", Files.readString(other.toPath()));
            assertFalse(racing.exists());
            assertEquals("changed by hand", Files.readString(edited.toPath()));
            assertEquals("my artwork", Files.readString(mine.toPath()));
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Game", 1),
                    Files.readString(file("roms/butterpollo/Game.art").toPath()));
            assertNull(store.legacyFingerprint(romsTree, esdeTree));
        } finally {
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void aFailedEntryReadStopsCleanupUntilAnExportOfTheSameSelectionSucceeds() throws Exception {
        hostGames("Game", "Racing", "Chess");
        exported();
        String previous = store.fingerprint();
        File edited = file("roms/butterpollo/Racing.art");
        String mine = Files.readString(edited.toPath()).replace("[app_name] Racing", "[app_name] Mine");
        Files.writeString(edited.toPath(), mine);
        Files.writeString(file("roms/butterpollo/Custom.art").toPath(), "my shortcut");
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            provider.failReadOnce = "Game.art";
            assertEquals(Collections.singletonList(FrontendLauncher.ES_DE), sync());
            assertTrue(store.failed());
            assertEquals(previous, store.fingerprint());
            assertArrayEquals(new String[] {"Chess.art", "Custom.art", "Game.art", "Racing.art"}, entries());

            exported();
            assertFalse(store.failed());
            assertNotEquals(previous, store.fingerprint());
            assertArrayEquals(new String[] {"Custom.art", "Racing.art"}, entries());
            assertEquals(mine, Files.readString(edited.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    /** 8.1.6 kept each game's original filename after a rename. Names here are in app ID order. */
    private void legacyExport(String... originalNames) throws Exception {
        FrontendExporter exporter = new FrontendExporter(context, computer);
        java.util.List<NvApp> apps = exporter.loadApps();
        for (NvApp app : apps) {
            String text = FrontendEntry.serialize(computer.uuid, computer.name, app.getAppUuid(),
                    app.getAppName(), app.getAppId()) + "[nightjar_export] 1\n";
            String name = originalNames.length == 0 ? app.getAppName() : originalNames[app.getAppId() - 1];
            Files.writeString(file("roms/butterpollo/" + name + ".art").toPath(), text);
        }
        context.getSharedPreferences(FrontendExportStore.PREFERENCES, Context.MODE_PRIVATE).edit()
                .putString("host:ES_DE:roms", romsTree.toString())
                .putString("host:ES_DE:esde", esdeTree.toString())
                .putString("host:ES_DE:apps", FrontendSync.fingerprint(computer.name, apps, exporter::artKey))
                .apply();
    }

    @Test
    public void anUpgradeUsesTheSameCatalogueEvenIfTheCacheVanishesDuringTheFolderScan() throws Exception {
        hostGames("Game", "Racing");
        legacyExport();
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            provider.beforeReadOnce = () -> assertTrue(CacheHelper.deleteCacheFile(
                    context.getCacheDir(), "applist", computer.uuid));

            assertTrue(sync().isEmpty());
            assertNull(provider.beforeReadOnce);
            assertEquals(0, entries().length);
            assertEquals(FrontendSync.fingerprint(computer.name, Collections.emptyList(), NvApp::getAssetCacheKey),
                    store.fingerprint());
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void duplicateLegacyShortcutsAreNeitherRemovedNorRewritten() throws Exception {
        hostGames("Game", "Racing", "Chess", "Puzzle", "Bowling");
        legacyExport();
        File game = file("roms/butterpollo/Game.art");
        File racing = file("roms/butterpollo/Racing.art");
        File chess = file("roms/butterpollo/Chess.art");
        File puzzle = file("roms/butterpollo/Puzzle.art");
        String removed = Files.readString(racing.toPath());
        String kept = Files.readString(puzzle.toPath());
        // Two redirected shortcuts, one pointing at a game being removed and one at a game being kept.
        Files.writeString(game.toPath(), removed);
        Files.writeString(chess.toPath(), kept);
        ConsoleRepository stars = new ConsoleRepository(context.getFilesDir(), null, null, null,
                System::currentTimeMillis, null);
        try {
            stars.setFavourite(computer.uuid, "PC", "", 4, "Puzzle", true);
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Chess.art", "Game.art", "Puzzle.art", "Racing.art"}, entries());
            assertEquals(removed, Files.readString(game.toPath()));
            assertEquals(removed, Files.readString(racing.toPath()));
            assertEquals(kept, Files.readString(chess.toPath()));
            assertEquals(kept, Files.readString(puzzle.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void redirectedLegacyShortcutsSurviveWhenTheOriginalIsEditedOrMoved() throws Exception {
        hostGames("Game", "Racing", "Chess", "Puzzle", "Bowling");
        legacyExport();
        File game = file("roms/butterpollo/Game.art");
        File racing = file("roms/butterpollo/Racing.art");
        File chess = file("roms/butterpollo/Chess.art");
        File puzzle = file("roms/butterpollo/Puzzle.art");
        String racingText = Files.readString(racing.toPath());
        String puzzleText = Files.readString(puzzle.toPath());
        Files.writeString(game.toPath(), racingText);
        Files.writeString(racing.toPath(), racingText + "# edited\n");
        Files.writeString(chess.toPath(), puzzleText);
        Files.move(puzzle.toPath(), file("saved-puzzle.art").toPath());
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Chess.art", "Game.art", "Racing.art"}, entries());
            assertEquals(racingText, Files.readString(game.toPath()));
            assertEquals(racingText + "# edited\n", Files.readString(racing.toPath()));
            assertEquals(puzzleText, Files.readString(chess.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void swappedGameTitlesDoNotMakeARedirectedLegacyShortcutSafeToRemove() throws Exception {
        assertSwappedShortcutsSurvive(original -> original + "# edited\n");
    }

    @Test
    public void aLeadingZeroStillIdentifiesTheSameLegacyTarget() throws Exception {
        assertSwappedShortcutsSurvive(original -> original.replace("[app_id] 2", "[app_id] 02"));
    }

    @Test
    public void aNameOnlyShortcutStillIdentifiesTheSameLegacyTarget() throws Exception {
        assertSwappedShortcutsSurvive(original -> original.replace("[app_id] 2\n", ""));
    }

    @Test
    public void anOverflowingIdDoesNotAuthorizeRemovingAMatchingTitle() throws Exception {
        assertSwappedShortcutsSurvive(original -> original.replace("[app_id] 2", "[app_id] 2147483648"));
    }

    @Test
    public void legacyTargetsUseTheLastNonemptyFieldsLikeTheLauncher() throws Exception {
        assertSwappedShortcutsSurvive(original -> "\uFEFF[host_uuid] other\r\n[ HOST_UUID ]\tHOST \r\n"
                + "[app_id] 3\n[ APP_ID ] \t+002 \r\n[app_id]  \n[nightjar_export] 0\n[Nightjar_Export] 1\n");
    }

    @Test
    public void aLegacyShortcutCanIdentifyBothThePcAndTheGameByName() throws Exception {
        assertSwappedShortcutsSurvive(original -> "[host_name] Other\n[Host_Name] PC\n[app_name] Chess\n"
                + "[APP_NAME] \tGame \n[app_id] \n[nightjar_export] 1\n");
    }

    private void assertSwappedShortcutsSurvive(java.util.function.UnaryOperator<String> edit) throws Exception {
        hostGames("Racing", "Game", "Chess");
        legacyExport("Game", "Racing", "Chess");
        File game = file("roms/butterpollo/Game.art");
        File racing = file("roms/butterpollo/Racing.art");
        String currentGame = Files.readString(racing.toPath());
        String edited = edit.apply(currentGame);
        assertNotEquals(currentGame, edited);
        Files.writeString(game.toPath(), currentGame);
        Files.writeString(racing.toPath(), edited);
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
            assertEquals(currentGame, Files.readString(game.toPath()));
            assertEquals(edited, Files.readString(racing.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void duplicateLegacyMarkersFollowTheStableGameIdOnlyOnTheSamePc() throws Exception {
        hostRenumberedGames();
        legacyExport();
        File alpha = file("roms/butterpollo/Alpha.art");
        File old = file("roms/butterpollo/Old.art");
        File other = file("roms/butterpollo/Other PC.art");
        String original = Files.readString(alpha.toPath());
        String oldAlpha = FrontendEntry.serialize("HOST", "PC", "ALPHA", "Old", 1) + "[nightjar_export] 1\n";
        String otherBeta = FrontendEntry.serialize("other", "Other PC", "beta", "Beta", 1) + "[nightjar_export] 1\n";
        Files.writeString(old.toPath(), oldAlpha);
        Files.writeString(other.toPath(), otherBeta);

        exported();
        assertEquals(original, Files.readString(alpha.toPath()));
        assertEquals(oldAlpha, Files.readString(old.toPath()));
        assertEquals(otherBeta, Files.readString(other.toPath()));
        // Beta reused Alpha's old numeric ID, but only one marked shortcut belongs to this PC's Beta.
        assertEquals(FrontendEntry.serializeExport("host", "PC", "beta", "Beta", 1),
                Files.readString(file("roms/butterpollo/Beta.art").toPath()));
    }

    @Test
    public void aHandwrittenShortcutCannotHideAVerifiedLegacyExportForTheSameGame() throws Exception {
        hostGames("Game", "Racing");
        legacyExport();
        File handwritten = file("roms/butterpollo/A.art");
        File racing = file("roms/butterpollo/Racing.art");
        String mine = "# My racing shortcut\n[host_uuid] host\n[app_id] 2\n";
        Files.writeString(handwritten.toPath(), mine);
        ConsoleRepository stars = new ConsoleRepository(context.getFilesDir(), null, null, null,
                System::currentTimeMillis, null);
        try {
            stars.setFavourite(computer.uuid, "PC", "", 2, "Racing", true);
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertEquals(mine, Files.readString(handwritten.toPath()));
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 2),
                    Files.readString(racing.toPath()));

            stars.setFavourite(computer.uuid, "PC", "", 2, "Racing", false);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"A.art"}, entries());
            assertEquals(mine, Files.readString(handwritten.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void collidingLegacyNamesCannotProveWhichGameOwnedTheFile() throws Exception {
        hostGames("Game", ".Game", "Racing", "Racing (PC)", "Racing (PC) (2)");
        // 8.1.6 stripped leading dots and added the PC name to resolve the collision.
        legacyExport("Game", "Game (PC)", "Racing", "Racing (PC)", "Racing (PC) (2)");
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            // Both titles ending in parentheses could also be collision names for Racing.
            assertArrayEquals(new String[] {"Game (PC).art", "Game.art", "Racing (PC) (2).art", "Racing (PC).art"},
                    entries());
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void aLoadingListingCannotHideADuplicateAndAuthorizeCleanup() throws Exception {
        Bundle loading = new Bundle();
        loading.putBoolean(DocumentsContract.EXTRA_LOADING, true);
        incompleteLegacyListing(loading, "Game.art");
    }

    @Test
    public void anEmptyListingWithAnErrorCannotConsumeTheUpgrade() throws Exception {
        Bundle error = new Bundle();
        error.putString(DocumentsContract.EXTRA_ERROR, "Folder unavailable");
        incompleteLegacyListing(error, null);
    }

    private void incompleteLegacyListing(Bundle extras, String partialEntry) throws Exception {
        hostGames("Game", "Racing", "Chess");
        legacyExport();
        String previous = store.fingerprint();
        File game = file("roms/butterpollo/Game.art");
        File racing = file("roms/butterpollo/Racing.art");
        String redirected = Files.readString(racing.toPath());
        Files.writeString(game.toPath(), redirected);
        provider.incompleteListing = extras;
        provider.partialEntry = partialEntry;
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertEquals(Collections.singletonList(FrontendLauncher.ES_DE), sync());
            assertTrue(store.failed());
            assertEquals(previous, store.fingerprint());
            assertEquals(previous, store.legacyFingerprint(romsTree, esdeTree));
            assertArrayEquals(new String[] {"Chess.art", "Game.art", "Racing.art"}, entries());
            assertEquals(redirected, Files.readString(game.toPath()));
            assertEquals(redirected, Files.readString(racing.toPath()));
            assertFalse(file("esde/custom_systems").exists());

            provider.incompleteListing = null;
            exported();
            assertFalse(store.failed());
            assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void ambiguousProviderNamesNeverHideASecondCopy() throws Exception {
        hostGames("Game", "Racing");
        legacyExport();
        File game = file("roms/butterpollo/Game.art");
        File racing = file("roms/butterpollo/Racing.art");
        String text = Files.readString(racing.toPath());
        Files.writeString(game.toPath(), text);
        try {
            assertEquals(Boolean.TRUE, ConsoleRepository.prepareFavouritesExport(context, true));
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            provider.displayNames.put("Game.art", "Racing.art");
            assertEquals(Collections.singletonList(FrontendLauncher.ES_DE), sync());
            assertTrue(store.failed());

            // The provider now reports two distinct names. Both still match the same original.
            provider.displayNames.put("Game.art", "racing.ART");
            exported();
            assertFalse(store.failed());
            assertEquals(text, Files.readString(game.toPath()));
            assertEquals(text, Files.readString(racing.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void anUpgradeChecksEachPlainMarkerAgainstTheLastCatalogueBeforeFiltering() throws Exception {
        hostGames("Game", "Racing", "Chess");
        legacyExport();
        File game = file("roms/butterpollo/Game.art");
        File racing = file("roms/butterpollo/Racing.art");
        String mine = Files.readString(game.toPath()).replace("[app_name] Game", "[app_name] Mine");
        Files.writeString(game.toPath(), mine);
        assertTrue(sync().isEmpty());
        assertEquals("unchanged sync verifies and migrates owned legacy files",
                FrontendEntry.serializeExport("host", "PC", "", "Racing", 2),
                Files.readString(racing.toPath()));

        ConsoleRepository stars = new ConsoleRepository(context.getFilesDir(), null, null, null,
                System::currentTimeMillis, null);
        try {
            stars.setFavourite(computer.uuid, "PC", "", 2, "Racing", true);
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
            assertEquals(mine, Files.readString(game.toPath()));
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 2),
                    Files.readString(racing.toPath()));

            stars.setFavourite(computer.uuid, "PC", "", 2, "Racing", false);
            assertTrue(sync().isEmpty());
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Game.art"}, entries());
            assertEquals(mine, Files.readString(game.toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void anUnchangedSyncVerifiesLegacyShortcutsSoLaterChangesReachThem() throws Exception {
        hostGames("Racing", "Chess", "Puzzle", "Game");
        for (int id = 1; id <= 4; id++) cover(id, (byte) id);
        legacyExport();
        File puzzle = file("roms/butterpollo/Puzzle.art");
        String mine = Files.readString(puzzle.toPath()).replace("[app_name] Puzzle", "[app_name] Mine");
        Files.writeString(puzzle.toPath(), mine);

        assertTrue(sync().isEmpty());
        assertArrayEquals(new String[] {"Chess.art", "Game.art", "Puzzle.art", "Racing.art"}, entries());
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Chess", 2),
                Files.readString(file("roms/butterpollo/Chess.art").toPath()));
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Game", 4),
                Files.readString(file("roms/butterpollo/Game.art").toPath()));
        assertEquals(mine, Files.readString(puzzle.toPath()));
        assertNull(store.legacyFingerprint(romsTree, esdeTree));

        provider.beforeReadOnce = () -> fail("An unchanged sync after verification must not read the folder");
        assertTrue(sync().isEmpty());
        assertNotNull(provider.beforeReadOnce);
        provider.beforeReadOnce = null;

        hostGames("Racing", "Chess", "Puzzle", "Game", "Late");
        cover(5, (byte) 5);
        assertTrue(sync().isEmpty());
        assertArrayEquals(new String[] {"Chess.art", "Game.art", "Late.art", "Puzzle.art", "Racing.art"}, entries());

        hostGamesWithIds("1", "Racing", "2", "Chess", "3", "Puzzle", "5", "Late");
        assertTrue(sync().isEmpty());
        assertArrayEquals(new String[] {"Chess.art", "Late.art", "Puzzle.art", "Racing.art"}, entries());

        ConsoleRepository stars = new ConsoleRepository(context.getFilesDir(), null, null, null,
                System::currentTimeMillis, null);
        try {
            stars.setFavourite(computer.uuid, "PC", "", 1, "Racing", true);
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Puzzle.art", "Racing.art"}, entries());
            assertEquals(mine, Files.readString(puzzle.toPath()));
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                    Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void aDeniedFolderDuringLegacyVerificationKeepsTheProofForARetry() throws Exception {
        hostGames("Racing", "Chess");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        legacyExport();
        String racing = Files.readString(file("roms/butterpollo/Racing.art").toPath());

        context.getContentResolver().releasePersistableUriPermission(romsTree, ACCESS);
        assertEquals(Collections.singletonList(FrontendLauncher.ES_DE), sync());
        assertTrue(store.failed());
        assertEquals(racing, Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        assertFalse(store.isCurrent(store.fingerprint()));
        assertNotNull(store.legacyFingerprint(romsTree, esdeTree));

        context.getContentResolver().takePersistableUriPermission(romsTree, ACCESS);
        exported();
        assertFalse(store.failed());
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        assertNull(store.legacyFingerprint(romsTree, esdeTree));
        hostGames("Racing");
        assertTrue(sync().isEmpty());
        assertArrayEquals(new String[] {"Racing.art"}, entries());
    }

    @Test
    public void anInterruptionWhileVerifyingLegacyShortcutsKeepsTheProof() throws Exception {
        hostGames("Racing", "Chess");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        legacyExport();
        File racing = file("roms/butterpollo/Racing.art");
        File chess = file("roms/butterpollo/Chess.art");
        String originalChess = Files.readString(chess.toPath());
        provider.writeSuffix = "Racing.art";
        provider.beforeWriteOnce = () -> answer(ComputerDetails.PERMISSION_VIEW);
        try {
            assertTrue(sync().isEmpty());
            assertNull(provider.beforeWriteOnce);
            assertTrue(FrontendExportStore.needsRetry(context, computer.uuid));
            assertFalse(store.failed());
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                    Files.readString(racing.toPath()));
            assertEquals(originalChess, Files.readString(chess.toPath()));
            assertNotNull(store.legacyFingerprint(romsTree, esdeTree));

            answer(ComputerDetails.PERMISSION_LAUNCH);
            assertTrue(sync().isEmpty());
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Chess", 2),
                    Files.readString(chess.toPath()));
            assertNull(store.legacyFingerprint(romsTree, esdeTree));
            assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));

            provider.beforeReadOnce = () -> fail("An unchanged sync after verification must not read the folder");
            assertTrue(sync().isEmpty());
            assertNotNull(provider.beforeReadOnce);
            provider.beforeReadOnce = null;
        } finally {
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void theFirstAnswerVerifiesALegacyExportBeforeAGameIsHidden() throws Exception {
        hostGames("Racing", "Chess");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        legacyExport();
        ComputerDetails live = new ComputerDetails(computer);
        live.state = ComputerDetails.State.ONLINE;
        live.pairState = PairingManager.PairState.PAIRED;
        live.permission = ComputerDetails.PERMISSION_LAUNCH;
        Map<String, ScheduledFuture<?>> pending = ReflectionHelpers.getStaticField(FrontendSync.class, "PENDING");
        GamesOutside.forgetHost(computer.uuid);
        try {
            ScheduledFuture<?> first;
            synchronized (pending) {
                GamesOutside.hostAnswered(context, live);
                first = pending.get(computer.uuid);
                assertNotNull("the first answer must verify a saved legacy export", first);
            }
            first.get(20, TimeUnit.SECONDS);
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                    Files.readString(file("roms/butterpollo/Racing.art").toPath()));
            assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));

            GamesOutside.forgetHost(computer.uuid);
            synchronized (pending) {
                GamesOutside.hostAnswered(context, live);
                assertNull("verification runs once, not on every answer", pending.get(computer.uuid));
            }

            context.getSharedPreferences(AppView.HIDDEN_APPS_PREF_FILENAME, Context.MODE_PRIVATE).edit()
                    .putStringSet(computer.uuid, new HashSet<>(Collections.singleton("2"))).apply();
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Racing.art"}, entries());
        } finally {
            synchronized (pending) {
                ScheduledFuture<?> leftover = pending.remove(computer.uuid);
                if (leftover != null) leftover.cancel(false);
            }
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    private void awaitPendingSync() throws Exception {
        Map<String, ScheduledFuture<?>> pending = ReflectionHelpers.getStaticField(FrontendSync.class, "PENDING");
        ScheduledFuture<?> job;
        synchronized (pending) {
            job = pending.get(computer.uuid);
            assertNotNull("the sync should be scheduled", job);
        }
        try {
            job.get(20, TimeUnit.SECONDS);
        } finally {
            synchronized (pending) {
                pending.remove(computer.uuid);
            }
        }
    }

    @Test
    public void hidingAGameBeforeTheFirstAnswerStillVerifiesLegacyShortcuts() throws Exception {
        hostGames("Racing", "Chess");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        legacyExport();
        new HiddenStore.Preferences(context).set(computer.uuid, 2, "", true);

        FrontendSync.appListChanged(context, computer);
        awaitPendingSync();

        assertArrayEquals(new String[] {"Racing.art"}, entries());
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));
    }

    @Test
    public void changingACoverBeforeTheFirstAnswerStillVerifiesLegacyShortcuts() throws Exception {
        hostGames("Racing", "Chess");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        legacyExport();
        NvApp racing = new FrontendExporter(context, computer).loadApps().get(0);
        assertEquals("Racing", racing.getAppName());
        assertTrue(ChosenPictures.choose(context, computer.uuid, racing, new byte[] {7}));

        FrontendSync.appListChanged(context, computer);
        awaitPendingSync();

        assertArrayEquals(new String[] {"Chess.art", "Racing.art"}, entries());
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Chess", 2),
                Files.readString(file("roms/butterpollo/Chess.art").toPath()));
        assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));
    }

    @Test
    public void changingACoverFromHomeOnANativeHostStillVerifiesLegacyShortcuts() throws Exception {
        String xml = "<root status_code=\"200\">"
                + "<App><AppTitle>Racing</AppTitle><ID>1</ID><UUID>racing-uuid</UUID><ArtVersion>1</ArtVersion></App>"
                + "<App><AppTitle>Chess</AppTitle><ID>2</ID><UUID>chess-uuid</UUID><ArtVersion>2</ArtVersion></App>"
                + "</root>";
        try (OutputStream out = CacheHelper.openCacheFileForOutput(context.getCacheDir(), "applist", computer.uuid)) {
            out.write(xml.getBytes(StandardCharsets.UTF_8));
        }
        legacyExport();
        NvApp applistRacing = new FrontendExporter(context, computer).loadApps().get(0);
        // Home builds NvApp from a native ConsoleSnapshot.Source (empty appUuid, native artwork hash as artVersion).
        NvApp homeRacing = new NvApp("Racing", 1, false);
        homeRacing.setStableId("racing-install");
        homeRacing.setArtVersion("native-cover-hash");
        assertNotEquals(applistRacing.getAssetCacheKey(), homeRacing.getAssetCacheKey());
        assertTrue(ChosenPictures.choose(context, computer.uuid, homeRacing, new byte[] {7}));
        NvApp homeChess = new NvApp("Chess", 2, false);
        homeChess.setStableId("chess-install");
        homeChess.setArtVersion("other-native-hash");
        ChosenPictures.automatic(context, computer.uuid, homeChess);

        FrontendSync.appListChanged(context, computer);
        awaitPendingSync();

        assertArrayEquals(new String[] {"Chess.art", "Racing.art"}, entries());
        assertEquals(FrontendEntry.serializeExport("host", "PC", "racing-uuid", "Racing", 1),
                Files.readString(file("roms/butterpollo/Racing.art").toPath()));
        assertEquals(FrontendEntry.serializeExport("host", "PC", "chess-uuid", "Chess", 2),
                Files.readString(file("roms/butterpollo/Chess.art").toPath()));
        assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));
    }

    @Test
    public void hidingFromConsoleRepositoryOnlyWritesLegacyStateWhenALegacyExportIsPending() throws Exception {
        hostGames("Racing", "Chess");
        computer.pairState = PairingManager.PairState.PAIRED;
        File legacyFile = new File(new File(context.getFilesDir(), "frontend_legacy"), Uri.encode(computer.uuid));
        ConsoleRepository repo = ConsoleRepository.create(context, "unique");
        try {
            ConsoleSnapshot initial = repo.cached(Collections.singletonList(computer));
            ConsoleSnapshot.Source chess = null;
            for (ConsoleSnapshot.Title title : initial.titles) {
                if ("Chess".equals(title.title)) chess = title.sources.get(0);
            }
            assertNotNull(chess);

            // Without a pending 8.1.6 export, hiding must not leave an orphan frontend_legacy file.
            repo.setHidden(Collections.singletonList(chess), true);
            assertFalse("no pending legacy export must create no frontend_legacy file", legacyFile.exists());
            repo.setHidden(Collections.singletonList(chess), false);
            assertFalse("unhiding with no pending legacy export must create no frontend_legacy file",
                    legacyFile.exists());

            // With a pending 8.1.6 export, hiding records the pre-change hidden set so verification still succeeds.
            legacyExport();
            repo.setHidden(Collections.singletonList(chess), true);
            assertTrue("pending legacy export must record pre-change hidden snapshot", legacyFile.isFile());

            FrontendSync.appListChanged(context, computer);
            awaitPendingSync();

            assertArrayEquals(new String[] {"Racing.art"}, entries());
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                    Files.readString(file("roms/butterpollo/Racing.art").toPath()));
            assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));
            assertFalse("saved sync must remove the legacy state file", legacyFile.exists());
        } finally {
            ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void hidingAGameBeforeThePcAnswersIsVerifiedOnItsFirstAnswer() throws Exception {
        hostGames("Racing", "Chess");
        cover(1, (byte) 1);
        cover(2, (byte) 2);
        legacyExport();
        new HiddenStore.Preferences(context).set(computer.uuid, 2, "", true);
        ComputerDetails live = new ComputerDetails(computer);
        live.state = ComputerDetails.State.ONLINE;
        live.pairState = PairingManager.PairState.PAIRED;
        live.permission = ComputerDetails.PERMISSION_LAUNCH;
        Map<String, ScheduledFuture<?>> pending = ReflectionHelpers.getStaticField(FrontendSync.class, "PENDING");
        GamesOutside.forgetHost(computer.uuid);
        try {
            synchronized (pending) {
                GamesOutside.hostAnswered(context, live);
                assertNotNull("the first answer must verify the saved legacy export", pending.get(computer.uuid));
            }
            awaitPendingSync();
            assertArrayEquals(new String[] {"Racing.art"}, entries());
            assertEquals(FrontendEntry.serializeExport("host", "PC", "", "Racing", 1),
                    Files.readString(file("roms/butterpollo/Racing.art").toPath()));
            assertFalse(FrontendExportStore.needsRetry(context, computer.uuid));

            GamesOutside.forgetHost(computer.uuid);
            synchronized (pending) {
                GamesOutside.hostAnswered(context, live);
                assertNull("verification runs once, not on every answer", pending.get(computer.uuid));
            }
        } finally {
            synchronized (pending) {
                ScheduledFuture<?> leftover = pending.remove(computer.uuid);
                if (leftover != null) leftover.cancel(false);
            }
            GamesOutside.forgetHost(computer.uuid);
        }
    }

    @Test
    public void aLegacyExportWithoutACachedAppListIsNotCheckedOnEveryLaunch() throws Exception {
        hostGames("Racing");
        legacyExport();
        CacheHelper.deleteCacheFile(context.getCacheDir(), "applist", computer.uuid);
        assertFalse("missing cached app list", FrontendExportStore.needsRetry(context, computer.uuid));

        hostGames();
        assertFalse("empty cached app list", FrontendExportStore.needsRetry(context, computer.uuid));

        try (OutputStream out = CacheHelper.openCacheFileForOutput(context.getCacheDir(), "applist", computer.uuid)) {
            // A blank cache file also gives no selection to verify.
        }
        assertFalse("blank cached app list", FrontendExportStore.needsRetry(context, computer.uuid));

        hostGames("Racing");
        assertTrue(FrontendExportStore.needsRetry(context, computer.uuid));
    }

    @Test
    public void manualUpdatesNeverAdoptAnEditedLegacyEntryEvenIfThePcLaterMatchesIt() throws Exception {
        hostGames("Game", "Racing");
        legacyExport();
        File game = file("roms/butterpollo/Game.art");
        String mine = Files.readString(game.toPath()).replace("[app_name] Game", "[app_name] Mine");
        Files.writeString(game.toPath(), mine);
        exported();
        assertEquals(mine, Files.readString(game.toPath()));
        hostGames("Mine", "Racing");
        exported();
        exported();
        assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
        assertEquals(mine, Files.readString(game.toPath()));
    }

    @Test
    public void onlyFavouritesFollowsTheStarsAndTheSwitch() throws Exception {
        com.limelight.nativeapi.ConsoleRepository stars = new com.limelight.nativeapi.ConsoleRepository(
                context.getFilesDir(), null, null, null, System::currentTimeMillis, null);
        try {
            hostGames("Game", "Racing", "Chess");
            exported();
            assertEquals(3, entries().length);
            stars.setFavourite(computer.uuid, "PC", "", 2, "Racing", true);
            // A saved star for an old game whose numeric id has been reused is not a match.
            stars.setFavourite(computer.uuid, "PC", "", 3, "Old game", true);
            // A star on another PC is not this one's.
            stars.setFavourite("other", "Other", "", 3, "Chess", true);
            FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
            assertTrue(sync().isEmpty());
            assertArrayEquals(new String[] {"Racing.art"}, entries());

            stars.setFavourite(computer.uuid, "PC", "", 1, "Game", true);
            sync();
            assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());

            stars.setFavourite(computer.uuid, "PC", "", 1, "Game", false);
            stars.setFavourite(computer.uuid, "PC", "", 2, "Racing", false);
            sync();
            assertEquals("no favourites, no games", 0, entries().length);

            FrontendExportStore.setOnlyFavourites(context, computer.uuid, false);
            sync();
            assertEquals(3, entries().length);
        } finally {
            com.limelight.nativeapi.ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void confirmedEmptyFavouritesRemoveOnlyOwnedFilesWhenEveryGameIsHidden() throws Exception {
        hostGames("Game");
        cover(1, (byte) 7);
        exported();
        File cover = file("esde/downloaded_media/butterpollo/covers/Game.png");
        assertTrue(cover.isFile());
        Files.writeString(file("roms/butterpollo/Custom.art").toPath(), "my shortcut");
        new com.limelight.nativeapi.HiddenStore.Preferences(context).set(computer.uuid, 1, "", true);
        sync();
        assertTrue(file("roms/butterpollo/Game.art").isFile());

        FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
        File stars = new File(context.getFilesDir(), "console/console_favourites.json");
        Files.createDirectories(stars.getParentFile().toPath());
        try {
            Files.writeString(stars.toPath(), "[");
            sync();
            assertTrue(file("roms/butterpollo/Game.art").isFile());
            Files.writeString(stars.toPath(), "[]");
            hostGames();
            sync();
            assertTrue(file("roms/butterpollo/Game.art").isFile());
            try (OutputStream out = CacheHelper.openCacheFileForOutput(context.getCacheDir(), "applist", computer.uuid)) {
                out.write("<root".getBytes(StandardCharsets.UTF_8));
            }
            sync();
            assertTrue(file("roms/butterpollo/Game.art").isFile());
            hostGames("Game");
            sync();
            assertArrayEquals(new String[] {"Custom.art"}, entries());
            assertFalse(cover.exists());
        } finally {
            com.limelight.nativeapi.ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void anUnreadableSnapshotOrDeniedPcCannotClearTheLauncher() throws Exception {
        hostGames("Game", "Racing");
        exported();
        String original = store.fingerprint();
        FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
        File stars = new File(context.getFilesDir(), "console/console_favourites.json");
        Files.createDirectories(stars.getParentFile().toPath());
        try {
            for (String invalid : new String[] {"", "[", "[{}]", "null"}) {
                Files.write(stars.toPath(), invalid.getBytes(StandardCharsets.UTF_8));
                sync();
                assertEquals(original, store.fingerprint());
                assertEquals(2, entries().length);
            }
            Files.delete(stars.toPath());
            sync();
            assertEquals(2, entries().length);
            Files.write(stars.toPath(), "[]".getBytes(StandardCharsets.UTF_8));
            computer.permission = ComputerDetails.PERMISSION_VIEW;
            sync();
            assertEquals(2, entries().length);
            computer.permission = -1;
            computer.pairState = com.limelight.nvstream.http.PairingManager.PairState.NOT_PAIRED;
            sync();
            assertEquals(2, entries().length);
            computer.pairState = null;
            computer.state = ComputerDetails.State.OFFLINE;
            sync();
            assertEquals(0, entries().length);
        } finally {
            com.limelight.nativeapi.ConsoleRepository.closeForTests(context.getFilesDir());
        }
    }

    @Test
    public void aRemovedPcForgetsTheSwitch() {
        FrontendExportStore.setOnlyFavourites(context, computer.uuid, true);
        assertFalse(FrontendExportStore.onlyFavourites(context, "other"));
        FrontendExportStore.forgetHost(context, computer.uuid);
        assertFalse(FrontendExportStore.onlyFavourites(context, computer.uuid));
    }

    @Test
    public void anUnchangedGameListExportsNothing() throws Exception {
        hostGames("Game", "Racing");
        exported();
        File game = file("roms/butterpollo/Game.art");
        Files.writeString(game.toPath(), "edited");

        assertTrue(sync().isEmpty());

        assertEquals("edited", Files.readString(game.toPath()));
    }

    @Test
    public void anAddedGameIsExportedWithItsCover() throws Exception {
        hostGames("Game");
        exported();
        hostGames("Game", "Racing");
        cover(2, (byte) 7);

        assertTrue(sync().isEmpty());

        assertArrayEquals(new String[] {"Game.art", "Racing.art"}, entries());
        assertArrayEquals(new byte[] {7}, Files.readAllBytes(file("esde/downloaded_media/butterpollo/covers/Racing.png").toPath()));
        // Synced once, the same list is not written again.
        Files.writeString(file("roms/butterpollo/Racing.art").toPath(), "edited");
        sync();
        assertEquals("edited", Files.readString(file("roms/butterpollo/Racing.art").toPath()));
    }

    @Test
    public void aRemovedGameLeavesWithItsCover() throws Exception {
        hostGames("Game", "Racing");
        cover(2, (byte) 7);
        exported();
        assertTrue(file("esde/downloaded_media/butterpollo/covers/Racing.png").isFile());
        hostGames("Game");

        sync();

        assertArrayEquals(new String[] {"Game.art"}, entries());
        assertFalse(file("esde/downloaded_media/butterpollo/covers/Racing.png").exists());
    }

    @Test
    public void aHiddenGameLeavesTheLauncher() throws Exception {
        hostGames("Game", "Racing");
        exported();
        context.getSharedPreferences(AppView.HIDDEN_APPS_PREF_FILENAME, Context.MODE_PRIVATE).edit()
                .putStringSet(computer.uuid, new HashSet<>(Collections.singleton("2"))).apply();

        sync();

        assertArrayEquals(new String[] {"Game.art"}, entries());
    }

    @Test
    public void aRenamedGameKeepsItsFile() throws Exception {
        hostGames("Game");
        exported();
        hostGames("Game Deluxe");

        sync();

        assertArrayEquals(new String[] {"Game.art"}, entries());
        assertTrue(Files.readString(file("roms/butterpollo/Game.art").toPath()).contains("[app_name] Game Deluxe"));
    }

    @Test
    public void aLostFolderStopsSyncingLoudlyUntilAnExportByHand() throws Exception {
        hostGames("Game");
        exported();
        context.getContentResolver().releasePersistableUriPermission(romsTree, ACCESS);
        hostGames("Game", "Racing");

        assertEquals(Collections.singletonList(FrontendLauncher.ES_DE), sync());
        assertTrue(store.failed());
        assertArrayEquals(new String[] {"Game.art"}, entries());
        // Stopped: later changes are not tried again behind the user's back.
        assertTrue(sync().isEmpty());

        context.getContentResolver().takePersistableUriPermission(romsTree, ACCESS);
        exported();
        assertFalse(store.failed());
    }

    @Test
    public void stoppingForgetsTheFolderAndLeavesItsFiles() throws Exception {
        hostGames("Game");
        exported();
        store.forget();
        hostGames("Racing");

        assertTrue(sync().isEmpty());

        assertNull(store.romsTree());
        assertArrayEquals(new String[] {"Game.art"}, entries());
        assertTrue(FrontendExportStore.exported(context, computer.uuid).isEmpty());
    }

    @Test
    public void onlyTheFailedFoldersMarkTheExportFailed() throws Exception {
        store.save(romsTree, esdeTree, "apps", new java.util.HashMap<String, String>());
        Uri oldEsde = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "old-esde");
        // A sync still writing the ES-DE folder the user just replaced.
        assertFalse(store.markFailed(romsTree, oldEsde));
        assertFalse(store.markFailed(romsTree, null));
        assertFalse(store.failed());

        // A sync failing after the user stopped syncing: nothing to mark or announce.
        store.forget();
        assertFalse(store.markFailed(romsTree, esdeTree));
        assertFalse(store.failed());
    }

    @Test
    public void noCachedGameListNeverEmptiesTheLauncher() throws Exception {
        hostGames("Game");
        exported();
        CacheHelper.deleteCacheFile(context.getCacheDir(), "applist", computer.uuid);

        sync();

        assertArrayEquals(new String[] {"Game.art"}, entries());
    }

    @Test
    public void fingerprintFollowsTheGamesNotTheirOrder() {
        NvApp game = new NvApp("Game", 1, false);
        NvApp racing = new NvApp("Racing", 2, false);
        assertEquals(FrontendSync.fingerprint("PC", Arrays.asList(game, racing), NvApp::getAssetCacheKey),
                FrontendSync.fingerprint("PC", Arrays.asList(racing, game), NvApp::getAssetCacheKey));
        assertNotEquals(FrontendSync.fingerprint("PC", Arrays.asList(game, racing), NvApp::getAssetCacheKey),
                FrontendSync.fingerprint("PC", Collections.singletonList(game), NvApp::getAssetCacheKey));
        assertNotEquals(FrontendSync.fingerprint("PC", Collections.singletonList(game), NvApp::getAssetCacheKey),
                FrontendSync.fingerprint("PC", Collections.singletonList(new NvApp("Game 2", 1, false)), NvApp::getAssetCacheKey));
        assertNotEquals(FrontendSync.fingerprint("PC", Collections.singletonList(game), NvApp::getAssetCacheKey),
                FrontendSync.fingerprint("Other PC", Collections.singletonList(game), NvApp::getAssetCacheKey));
    }
}
