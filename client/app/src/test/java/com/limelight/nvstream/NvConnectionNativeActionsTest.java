package com.limelight.nvstream;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.fail;

import android.app.Application;

import com.limelight.nativeapi.NativeApiException;
import com.limelight.nativeapi.NativeApiTransport;
import com.limelight.nativeapi.HostEndpoint;
import com.limelight.nativeapi.NativeSession;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.http.HostCapabilities;
import com.limelight.nvstream.http.LimelightCryptoProvider;
import com.limelight.nvstream.http.NvHTTP;
import com.limelight.nvstream.http.PairingManager;
import com.limelight.nvstream.http.TestHosts;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

import java.io.IOException;
import java.lang.reflect.Field;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** The stream's end-of-session actions: native API hosts get the native calls, the others keep Quit app. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class)
public class NvConnectionNativeActionsTest {
    private static final HostCapabilities NATIVE = TestHosts.caps("<root status_code=\"200\">"
            + "<RustHostVersion>3.0.0</RustHostVersion><PairStatus>1</PairStatus>"
            + "<NativeApiVersion>1</NativeApiVersion></root>");
    private static final String SESSION = "{\"ok\":{\"revision\":3,\"state\":\"idle\",\"owner\":\"none\","
            + "\"app\":null,\"game_running\":false,\"actions\":[]}}";

    private static final class Recording implements NativeApiTransport {
        final List<String> arguments = new CopyOnWriteArrayList<>();
        final CountDownLatch called = new CountDownLatch(1);
        volatile boolean hostControl = true;
        /** The capabilities' permissions.usb, as JSON; empty leaves it out. */
        volatile String usb = "";
        /** The answer to Close game, when it is not the session. */
        volatile String closeReply;
        /** The capabilities' feature list, as JSON. */
        volatile String features = "";
        /** The answer to the couch menu. */
        volatile String couchMenuReply = "{\"ok\":{\"open\":true}}";

        @Override public String request(HostEndpoint host, String op, String argument) throws NativeApiException {
            if (op.equals("capabilities")) {
                called.countDown();
                return "{\"ok\":{\"api_version\":1,\"host\":{\"name\":\"PC\",\"version\":\"3.0.0\"},\"features\":[" + features + "],"
                        + "\"permissions\":{\"list\":true,\"view\":true,\"launch\":true,\"host_control\":" + hostControl
                        + (usb.isEmpty() ? "" : ",\"usb\":" + usb) + "}}}";
            }
            if (op.equals("couch_menu")) {
                arguments.add(argument);
                return couchMenuReply;
            }
            if (op.equals("restore_pc_target")) {
                arguments.add("restore:" + argument);
                return closeReply == null ? SESSION : closeReply;
            }
            if (op.equals("close_game_target")) {
                arguments.add("target:" + argument);
                return closeReply == null ? SESSION : closeReply;
            }
            if (!op.equals("session_action")) {
                throw new NativeApiException(NativeApiException.Kind.INVALID_ARGUMENT, op);
            }
            arguments.add(argument);
            called.countDown();
            return closeReply != null && argument.equals("close_game") ? closeReply : SESSION;
        }
    }

    private static final class Http extends NvHTTP {
        final HostCapabilities caps;
        int quits;
        final List<String> targeted = new CopyOnWriteArrayList<>();

        Http(HostCapabilities caps, LimelightCryptoProvider crypto) throws IOException {
            super(new ComputerDetails.AddressTuple("127.0.0.1", 47989), 47984, "test", null, crypto);
            this.caps = caps;
        }

        @Override public ComputerDetails getComputerDetails(boolean fetchAppList) {
            ComputerDetails details = new ComputerDetails();
            details.uuid = "host";
            details.caps = caps;
            details.pairState = PairingManager.PairState.PAIRED;
            return details;
        }

        @Override public boolean quitApp() {
            quits++;
            return true;
        }

        @Override public boolean quitApp(String target) {
            if (target == null) return quitApp();
            targeted.add(target);
            return true;
        }
    }

    private static NvConnection connection(HostCapabilities caps, Http[] http, Recording transport) throws Exception {
        com.limelight.nvstream.http.LimelightCryptoProvider identity =
                com.limelight.nativeapi.NativeApiFixtures.crypto();
        NvConnection connection = new NvConnection(null, new ComputerDetails.AddressTuple("127.0.0.1", 47989),
                47984, "test", new StreamConfiguration.Builder().build(), identity,
                identity.getClientCertificate());
        connection.getHostDetails().caps = caps;
        connection.setNativeApiTransport(transport);
        http[0] = new Http(caps, identity);
        Field field = NvConnection.class.getDeclaredField("http");
        field.setAccessible(true);
        field.set(connection, http[0]);
        return connection;
    }

    private static HostCapabilities running(String target) {
        return TestHosts.caps("<root status_code=\"200\"><RustHostVersion>3.0.0</RustHostVersion>"
                + "<PairStatus>1</PairStatus><NativeApiVersion>1</NativeApiVersion>"
                + "<GameQuitTarget>" + target + "</GameQuitTarget></root>");
    }

    @Test
    public void aNewPollCannotRetargetQuitOrItsPermissionFallback() throws Exception {
        String played = "73.73234ea1-70ad-4b79-b664-bdc2bd42bdf1.0";
        Http[] http = new Http[1];
        Recording transport = new Recording();
        transport.features = "\"session.targeted_quit\"";
        NvConnection connection = connection(running("12.824030e4-085c-466b-bd4b-b7b4800591a4.1"), http, transport);
        connection.context.gameQuitTarget = running(played).gameQuitTarget();
        connection.closeGame();
        assertEquals(List.of("target:" + played), transport.arguments);
        assertTrue(http[0].targeted.isEmpty());

        transport.closeReply = "{\"error\":{\"kind\":\"status\",\"message\":\"changed\",\"http_status\":409,"
                + "\"code\":\"not_session_owner\"}}";
        assertThrows(IOException.class, connection::closeGame);
        assertTrue(http[0].targeted.isEmpty());
        transport.closeReply = "{\"error\":{\"kind\":\"status\",\"message\":\"denied\",\"http_status\":403,"
                + "\"code\":\"host_control_required\"}}";
        connection.closeGame();
        assertEquals(List.of(played), http[0].targeted);
        transport.hostControl = false;
        connection.closeGame();
        assertEquals(List.of(played, played), http[0].targeted);
        transport.hostControl = true;
        transport.features = "";
        connection.closeGame();
        assertEquals(List.of(played, played, played), http[0].targeted);
        assertEquals(List.of("target:" + played, "target:" + played, "target:" + played), transport.arguments);
        assertEquals(0, http[0].quits);
    }

    @Test
    public void aSeparateGameKeepsItsOwnTargetWithoutHostControlAndNeverEndsThePcSession() throws Exception {
        String scope = "73.73234ea1-70ad-4b79-b664-bdc2bd42bdf1.stream";
        Http[] http = new Http[1];
        Recording transport = new Recording();
        transport.features = "\"session.targeted_quit\"";
        NvConnection connection = connection(running("12.824030e4-085c-466b-bd4b-b7b4800591a4.1"), http, transport);
        connection.context.gameQuitTarget = TestHosts.separateGame(scope);
        assertThrows(IOException.class, () -> connection.nativeSessionAction(NativeSession.ActionId.END));
        connection.closeGame();
        assertEquals(List.of("target:" + scope), transport.arguments);
        transport.hostControl = false;
        connection.closeGame();
        connection.quitApp();
        assertEquals(List.of("target:" + scope), transport.arguments);
        assertEquals(List.of(scope, scope), http[0].targeted);
        assertEquals(0, http[0].quits);
    }

    @Test
    public void leaveAndRestoreRejectsALateEndEvenWhenTheSameGameReturns() throws Exception {
        String game = "73.73234ea1-70ad-4b79-b664-bdc2bd42bdf1.";
        Recording transport = new Recording();
        transport.hostControl = false;
        NvConnection connection = connection(running(game + "1"), new Http[1], transport);
        connection.context.gameQuitTarget = running(game + "0").gameQuitTarget();
        assertThrows(IOException.class, () -> connection.nativeSessionAction(NativeSession.ActionId.END));
        assertTrue(transport.arguments.isEmpty());
        connection.context.gameQuitTarget = running(game + "1").gameQuitTarget();
        assertThrows(IOException.class, () -> connection.nativeSessionAction(NativeSession.ActionId.END));
        assertTrue("no unscoped End on an older host", transport.arguments.isEmpty());
        transport.features = "\"session.targeted_end\"";
        connection.nativeSessionAction(NativeSession.ActionId.END);
        assertEquals(List.of("restore:" + game + "1"), transport.arguments);
        transport.closeReply = "{\"error\":{\"kind\":\"status\",\"status\":409,\"code\":\"no_session\",\"message\":\"Changed\"}}";
        assertThrows(IOException.class, () -> connection.nativeSessionAction(NativeSession.ActionId.END));
        assertEquals(List.of("restore:" + game + "1", "restore:" + game + "1"), transport.arguments);
    }

    @Test
    public void aLateTargetAdvertisementNeverAuthorizesLegacyQuitEvenWithoutHostControl() throws Exception {
        for (HostCapabilities caps : List.of(NATIVE, running("none"))) {
            Http[] http = new Http[1];
            Recording transport = new Recording();
            transport.features = "\"session.targeted_quit\"";
            transport.hostControl = false;
            NvConnection connection = connection(caps, http, transport);
            assertThrows(IOException.class, connection::closeGame);
            if (caps != NATIVE) assertThrows(IOException.class, connection::quitApp);
            assertTrue(transport.arguments.isEmpty());
            assertTrue(http[0].targeted.isEmpty());
            assertEquals(0, http[0].quits);
        }
    }

    @Test
    public void aMissingScopeIsNotPermissionToQuitWhateverRunsNow() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        NvConnection connection = connection(NATIVE, http, transport);
        connection.context.gameQuitTarget = running("none").gameQuitTarget();
        assertThrows(IOException.class, connection::closeGame);
        assertThrows(IOException.class, connection::quitApp);
        assertTrue(transport.arguments.isEmpty());
        assertTrue(http[0].targeted.isEmpty());
        assertEquals(0, http[0].quits);
    }

    @Test
    public void aNativeHostWithHostControlClosesTheGameThroughTheNativeApi() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        NvConnection connection = connection(NATIVE, http, transport);
        assertTrue(connection.hasNativeSessionActions());
        connection.closeGame();
        assertEquals(List.of("close_game"), transport.arguments);
        assertEquals(0, http[0].quits);
        assertThrows(IOException.class, () -> connection.nativeSessionAction(NativeSession.ActionId.END));
        assertEquals(List.of("close_game"), transport.arguments);
    }

    @Test
    public void aNativeHostWithoutHostControlQuitsTheAppTheClassicWay() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        transport.hostControl = false;
        NvConnection connection = connection(NATIVE, http, transport);
        connection.closeGame();
        assertTrue(transport.arguments.isEmpty());
        assertEquals(1, http[0].quits);
        // A legacy session could be a separate game that End would close.
        assertThrows(IOException.class, () -> connection.nativeSessionAction(NativeSession.ActionId.END));
        assertTrue(transport.arguments.isEmpty());
    }

    @Test
    public void aHostControlPermissionRevokedMeanwhileFallsBackToQuitApp() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        transport.closeReply = "{\"error\":{\"kind\":\"status\",\"message\":\"Turn it on.\",\"http_status\":403,"
                + "\"code\":\"host_control_required\"}}";
        NvConnection connection = connection(NATIVE, http, transport);
        connection.closeGame();
        assertEquals(List.of("close_game"), transport.arguments);
        assertEquals(1, http[0].quits);
    }

    @Test
    public void theStreamMenuLearnsHostControlFromTheCapabilities() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        NvConnection connection = connection(NATIVE, http, transport);
        assertFalse(connection.hasNativeHostControl());
        connection.refreshNativeHostControl();
        assertTrue(transport.called.await(5, TimeUnit.SECONDS));
        for (int i = 0; i < 400 && !connection.hasNativeHostControl(); i++) {
            Thread.sleep(5);
        }
        assertTrue(connection.hasNativeHostControl());
    }

    @Test
    public void theHostMenuItemFollowsTheCapabilityAndARefusalKeepsTheHostsMessage() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        NvConnection connection = connection(NATIVE, http, transport);
        connection.refreshNativeHostControl();
        assertTrue(transport.called.await(5, TimeUnit.SECONDS));
        for (int i = 0; i < 400 && !connection.hasNativeHostControl(); i++) {
            Thread.sleep(5);
        }
        assertFalse("Without session.couch_menu there is no host menu", connection.hasNativeCouchMenu());

        transport.features = "\"session.couch_menu\"";
        connection.refreshNativeHostControl();
        for (int i = 0; i < 400 && !connection.hasNativeCouchMenu(); i++) {
            Thread.sleep(5);
        }
        assertTrue(connection.hasNativeCouchMenu());

        connection.openHostMenu();
        assertEquals(List.of("{\"open\":true}"), transport.arguments);

        transport.couchMenuReply = "{\"error\":{\"kind\":\"api\",\"message\":\"Only the device streaming may open it.\","
                + "\"http_status\":403,\"code\":\"not_session_owner\"}}";
        try {
            connection.openHostMenu();
            fail();
        } catch (IOException e) {
            assertEquals("Only the device streaming may open it.", e.getMessage());
            assertEquals("not_session_owner", ((NativeApiException) e.getCause()).getCode());
        }
        transport.couchMenuReply = "{\"ok\":{\"open\":false}}";
        try {
            connection.openHostMenu();
            fail("A menu the host did not open is no success");
        } catch (IOException expected) {
            // Told to the user like any other refusal.
        }
    }

    /** The stream menu's USB devices row: the host's {@code usb} feature and this device's USB permission. */
    @Test
    public void usbForwardingNeedsTheHostsFeatureAndThisDevicesPermission() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        transport.features = "\"usb\"";
        transport.usb = "true";
        NvConnection connection = connection(NATIVE, http, transport);
        assertFalse("Nothing is offered before the capabilities answer", connection.offersUsbForwarding());
        assertUsbForwarding(connection, true);

        transport.features = "";
        assertUsbForwarding(connection, false);
        transport.features = "\"usb\"";
        assertUsbForwarding(connection, true);
        transport.usb = "false";
        assertUsbForwarding(connection, false);
        transport.usb = "true";
        assertUsbForwarding(connection, true);
        // A host that leaves the permission out refuses it.
        transport.usb = "";
        assertUsbForwarding(connection, false);
    }

    private static void assertUsbForwarding(NvConnection connection, boolean expected) throws InterruptedException {
        connection.refreshNativeHostControl();
        for (int i = 0; i < 400 && connection.offersUsbForwarding() != expected; i++) {
            Thread.sleep(5);
        }
        assertEquals(expected, connection.offersUsbForwarding());
    }

    @Test
    public void anotherHostKeepsQuitAppAndTheNativeActionsRefuse() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        NvConnection connection = connection(TestHosts.fixture("sunshine-serverinfo.xml"), http, transport);
        assertFalse(connection.hasNativeSessionActions());
        connection.closeGame();
        assertEquals(1, http[0].quits);
        try {
            connection.nativeSessionAction(NativeSession.ActionId.END);
            fail("A host without the native API has no End session");
        } catch (IOException expected) {
            // The menu never offers it either.
        }
        connection.announceDisconnect();
        assertTrue(transport.arguments.isEmpty());
    }

    @Test
    public void leavingAStreamAnnouncesTheDisconnectOnlyToANativeHost() throws Exception {
        Http[] http = new Http[1];
        Recording transport = new Recording();
        NvConnection connection = connection(NATIVE, http, transport);
        connection.announceDisconnect();
        assertTrue(transport.called.await(5, TimeUnit.SECONDS));
        assertEquals(List.of("disconnect"), transport.arguments);
        assertEquals(0, http[0].quits);
    }
}
