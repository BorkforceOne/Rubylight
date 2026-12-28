/** Main-process gating in {@link NightjarApplication} so stream child processes never steal private networks or wipe main-process state. */
package com.limelight;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.app.Application;
import android.content.Context;

import com.limelight.computers.PrivateNetworks;
import com.limelight.computers.WakeRelayHost;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicInteger;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28, application = Application.class,
        shadows = com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class NightjarApplicationTest {
    private Application baseApp;
    private File tempCmdline;

    private static final class TestNightjarApplication extends NightjarApplication {
        void attachForTest(Context base) {
            attachBaseContext(base);
        }
    }

    @Before
    public void setUp() {
        baseApp = RuntimeEnvironment.getApplication();
        NightjarApplication.processNameForTest = null;
        NightjarApplication.selfCmdlineForTest = null;
        NightjarApplication.privateNetworksStarter = PrivateNetworks::start;
    }

    @After
    public void tearDown() {
        NightjarApplication.processNameForTest = null;
        NightjarApplication.selfCmdlineForTest = null;
        NightjarApplication.privateNetworksStarter = PrivateNetworks::start;
        if (tempCmdline != null) {
            tempCmdline.delete();
            tempCmdline = null;
        }
    }

    @Test
    public void mainProcessStartsPrivateNetworksAndChildProcessesSkipIt() throws Exception {
        String pkg = baseApp.getPackageName();
        AtomicInteger starts = new AtomicInteger();
        NightjarApplication.privateNetworksStarter = ctx -> starts.incrementAndGet();

        // Main process starts PrivateNetworks once.
        NightjarApplication.processNameForTest = pkg;
        assertTrue(NightjarApplication.isMainProcess(baseApp));
        assertTrue(WakeRelayHost.isMainProcess(baseApp));
        TestNightjarApplication mainApp = new TestNightjarApplication();
        mainApp.attachForTest(baseApp);
        mainApp.nativeLoadThread.join(5_000);
        assertEquals("main process must start PrivateNetworks", 1, starts.get());

        // Stream child processes (:screen2, :split1, :split2) must never start PrivateNetworks.
        for (String suffix : new String[] {":screen2", ":split1", ":split2"}) {
            starts.set(0);
            NightjarApplication.processNameForTest = pkg + suffix;
            assertFalse("child process " + suffix + " is not main", NightjarApplication.isMainProcess(baseApp));
            assertFalse("WakeRelayHost agrees " + suffix + " is not main", WakeRelayHost.isMainProcess(baseApp));
            TestNightjarApplication childApp = new TestNightjarApplication();
            childApp.attachForTest(baseApp);
            childApp.nativeLoadThread.join(5_000);
            assertEquals("child process " + suffix + " must skip PrivateNetworks.start", 0, starts.get());
        }
    }

    @Test
    public void childProcessesSkipMainOnlyStartupAndPreserveStagedDownloads() throws Exception {
        String pkg = baseApp.getPackageName();
        File cacheDir = new File(baseApp.getCacheDir(), "picked-downloads");
        cacheDir.mkdirs();
        File activePart = new File(cacheDir, "save-active.part");
        try (FileOutputStream out = new FileOutputStream(activePart)) {
            out.write(42);
        }
        try {
            NightjarApplication.privateNetworksStarter = ctx -> { };
            for (String suffix : new String[] {":screen2", ":split1", ":split2"}) {
                NightjarApplication.processNameForTest = pkg + suffix;
                TestNightjarApplication childApp = new TestNightjarApplication();
                childApp.attachForTest(baseApp);
                childApp.nativeLoadThread.join(5_000);
                childApp.onCreate();
            }
            // Wait briefly for any stray background cleanup thread; child processes must not sweep.
            Thread.sleep(50);
            assertTrue("child process must not sweep main-process staged downloads", activePart.isFile());
        } finally {
            activePart.delete();
        }
    }

    @Test
    public void api28UsesApplicationGetProcessNameWhenNoTestOverrideIsSet() {
        assertEquals(Application.getProcessName(), NightjarApplication.currentProcessName(baseApp));
        assertEquals(baseApp.getPackageName().equals(Application.getProcessName()),
                NightjarApplication.isMainProcess(baseApp));
    }

    @Test
    @Config(sdk = 26)
    public void preApi28FallbackResolvesActivityManagerAndProcSelfCmdline() throws Exception {
        String pkg = baseApp.getPackageName();
        // Default Robolectric ActivityManager reports the main process on API 26.
        assertEquals(pkg, NightjarApplication.currentProcessName(baseApp));
        assertTrue(NightjarApplication.isMainProcess(baseApp));

        // When ActivityManager is unavailable or lacks an entry, fall back to /proc/self/cmdline.
        Context noActivityManager = new android.content.ContextWrapper(baseApp) {
            @Override
            public Object getSystemService(String name) {
                return Context.ACTIVITY_SERVICE.equals(name) ? null : super.getSystemService(name);
            }
        };
        tempCmdline = File.createTempFile("cmdline-", ".tmp", baseApp.getCacheDir());
        NightjarApplication.selfCmdlineForTest = tempCmdline;

        for (String suffix : new String[] {":screen2", ":split1", ":split2"}) {
            try (FileOutputStream out = new FileOutputStream(tempCmdline)) {
                out.write((pkg + suffix + "\0").getBytes(StandardCharsets.UTF_8));
            }
            assertEquals(pkg + suffix, NightjarApplication.currentProcessName(noActivityManager));
            assertFalse("pre-API 28 child process " + suffix + " is not main",
                    NightjarApplication.isMainProcess(noActivityManager));
        }

        try (FileOutputStream out = new FileOutputStream(tempCmdline)) {
            out.write((pkg + "\0").getBytes(StandardCharsets.UTF_8));
        }
        assertEquals(pkg, NightjarApplication.currentProcessName(noActivityManager));
        assertTrue(NightjarApplication.isMainProcess(noActivityManager));
    }
}
