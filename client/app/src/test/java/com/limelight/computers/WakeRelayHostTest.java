package com.limelight.computers;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.robolectric.Shadows.shadowOf;

import android.app.Application;
import android.content.Intent;
import android.preference.PreferenceManager;

import com.limelight.preferences.SettingsCatalogGen;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.android.controller.ServiceController;
import org.robolectric.annotation.Config;

import java.util.ArrayList;
import java.util.List;

/** Android TV wake relay: the switch's availability, restart after boot, and pause while streaming. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28, application = Application.class, qualifiers = "w400dp-h800dp-port")
public class WakeRelayHostTest {
    private final Application app = RuntimeEnvironment.getApplication();
    private WakeRelayService.Engine originalEngine;

    private static final class FakeEngine implements WakeRelayService.Engine {
        final List<Boolean> streaming = new ArrayList<>();
        int opened;
        int stopped;

        @Override
        public long open(String filesDir, String deviceName) {
            opened++;
            return 42;
        }

        @Override
        public void sync(long handle, boolean enabled, boolean streaming) {
            assertTrue(enabled);
            this.streaming.add(streaming);
        }

        @Override
        public void stop(long handle) {
            stopped++;
        }
    }

    @Before
    public void setUp() {
        PreferenceManager.getDefaultSharedPreferences(app).edit().clear().commit();
        originalEngine = WakeRelayService.engine;
    }

    @After
    public void tearDown() {
        WakeRelayService.engine = originalEngine;
        PreferenceManager.getDefaultSharedPreferences(app).edit().clear().commit();
    }

    @Test
    public void aPhoneNeverShowsOrStartsTheRelay() {
        assertFalse(WakeRelayHost.supported(app));
        PreferenceManager.getDefaultSharedPreferences(app).edit()
                .putBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, true).commit();
        assertFalse("a phone never starts the relay", WakeRelayHost.enabled(app));
    }

    @Test
    @Config(qualifiers = "television")
    public void televisionSupportsTheSwitchOffByDefault() {
        assertTrue(WakeRelayHost.supported(app));
        assertFalse(WakeRelayHost.enabled(app));
        PreferenceManager.getDefaultSharedPreferences(app).edit()
                .putBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, true).commit();
        assertTrue(WakeRelayHost.enabled(app));
    }

    @Test
    @Config(qualifiers = "television")
    public void bootStartsWithTheSwitchOnAndDoesNothingWhenOff() {
        new WakeRelayBootReceiver().onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        Intent off = shadowOf(app).getNextStartedService();
        assertTrue(off == null);

        PreferenceManager.getDefaultSharedPreferences(app).edit()
                .putBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, true).commit();
        new WakeRelayBootReceiver().onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        Intent start = shadowOf(app).getNextStartedService();
        assertNotNull(start);
        assertEquals(WakeRelayService.class.getName(), start.getComponent().getClassName());
        assertEquals(WakeRelayService.ACTION_START, start.getAction());
    }

    @Test
    @Config(qualifiers = "television")
    public void servicePausesWhileStreamingResumesAndStopsCleanly() {
        PreferenceManager.getDefaultSharedPreferences(app).edit()
                .putBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, true).commit();
        FakeEngine fake = new FakeEngine();
        WakeRelayService.engine = fake;
        ServiceController<WakeRelayService> controller = Robolectric.buildService(WakeRelayService.class).create();
        WakeRelayService service = controller.get();

        assertEquals(android.app.Service.START_STICKY,
                service.onStartCommand(new Intent(app, WakeRelayService.class)
                        .setAction(WakeRelayService.ACTION_START), 0, 1));
        assertEquals(1, fake.opened);
        assertEquals(List.of(false), fake.streaming);

        service.onStartCommand(new Intent(app, WakeRelayService.class)
                .setAction(WakeRelayService.ACTION_STREAM_STARTED).putExtra(WakeRelayService.EXTRA_TOKEN, "a"), 0, 2);
        assertEquals(List.of(false, true), fake.streaming);

        service.onStartCommand(new Intent(app, WakeRelayService.class)
                .setAction(WakeRelayService.ACTION_STREAM_ENDED).putExtra(WakeRelayService.EXTRA_TOKEN, "a"), 0, 3);
        assertEquals(List.of(false, true, false), fake.streaming);

        service.onDestroy();
        assertEquals(1, fake.stopped);
    }

    @Test
    @Config(qualifiers = "television")
    public void notificationTurnOffClearsTheSwitchAndStopsTheWorker() {
        PreferenceManager.getDefaultSharedPreferences(app).edit()
                .putBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, true).commit();
        FakeEngine fake = new FakeEngine();
        WakeRelayService.engine = fake;
        ServiceController<WakeRelayService> controller = Robolectric.buildService(WakeRelayService.class).create();
        WakeRelayService service = controller.get();
        service.onStartCommand(new Intent(app, WakeRelayService.class).setAction(WakeRelayService.ACTION_START), 0, 1);
        service.onStartCommand(new Intent(app, WakeRelayService.class).setAction(WakeRelayService.ACTION_TURN_OFF), 0, 2);
        assertFalse(PreferenceManager.getDefaultSharedPreferences(app)
                .getBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, true));
        assertEquals(1, fake.stopped);
    }
}
