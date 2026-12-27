package com.limelight.console;

import com.limelight.nvstream.http.ComputerDetails;

import java.util.Arrays;
import java.util.List;
import java.util.function.LongSupplier;

/**
 * What a screen last drew its PCs from. The feed reports every PC with every poll, a second or two apart, whether
 * or not anything about it changed; a screen asks here first, so only news reads the library and binds the cards
 * again. It compares every field of a PC ({@link ComputerDetails#fields}) and not only the ones a screen is known
 * to read: a redraw too many costs little, a missed one leaves the screen out of date.
 */
final class HostsDrawn {
    /**
     * The cards say how long ago a game was played, so a screen left open still redraws when the clock has moved
     * on this far.
     */
    static final long CLOCK_STEP_MS = 60_000;

    private final LongSupplier clock;
    private Object[] drawn;
    private long minute;

    HostsDrawn() {
        this(System::currentTimeMillis);
    }

    /** @param clock the wall clock in milliseconds; tests hold it still */
    HostsDrawn(LongSupplier clock) {
        this.clock = clock;
    }

    /**
     * A reload starts from these PCs.
     *
     * @param waiting the feed still waits for a saved PC ({@link HostFeed#waiting}); Home's empty state follows it
     */
    void set(List<ComputerDetails> hosts, boolean waiting) {
        drawn = key(hosts, waiting);
        minute = clock.getAsLong() / CLOCK_STEP_MS;
    }

    /** The next poll reloads whatever it brings. */
    void forget() {
        drawn = null;
    }

    /** Whether a reload now would start from anything the last one did not have. */
    boolean changed(List<ComputerDetails> hosts, boolean waiting) {
        return minute != clock.getAsLong() / CLOCK_STEP_MS || hostsChanged(hosts, waiting);
    }

    /** A start waits for news of its PC. Updating relative times can wait until the read finishes. */
    boolean hostsChanged(List<ComputerDetails> hosts, boolean waiting) {
        return drawn == null || !Arrays.deepEquals(drawn, key(hosts, waiting));
    }

    private static Object[] key(List<ComputerDetails> hosts, boolean waiting) {
        Object[] key = new Object[hosts.size() + 1];
        key[0] = waiting;
        for (int i = 0; i < hosts.size(); i++) {
            key[i + 1] = hosts.get(i).fields();
        }
        return key;
    }
}
