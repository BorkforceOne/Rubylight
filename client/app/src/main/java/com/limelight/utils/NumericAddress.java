/** A numeric host address, without a DNS lookup on the way into or out of a stream. */
package com.limelight.utils;

import java.net.InetAddress;
import java.net.UnknownHostException;

public final class NumericAddress {
    private NumericAddress() {}

    public static InetAddress parse(String address) {
        if (address == null || address.isEmpty()) return null;
        boolean ipv6 = address.indexOf(':') >= 0;
        for (int i = 0; i < address.length(); i++) {
            char c = address.charAt(i);
            boolean allowed = Character.isDigit(c) || c == '.' || (ipv6 && (Character.digit(c, 16) >= 0 || c == ':' || c == '%'));
            if (!allowed) return null;
        }
        try {
            return InetAddress.getByName(address);
        } catch (UnknownHostException e) {
            return null;
        }
    }
}
