package org.netgo.client

import java.net.InetAddress
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DirectNetworkTest {
    @Test fun classifiesUnicastDirectTargets() {
        for (ip in listOf("10.1.2.3", "172.16.0.1", "172.31.255.254", "192.168.1.2", "169.254.1.2",
            "100.64.0.1", "100.127.255.254", "::ffff:192.168.1.2", "fe80::1", "fc00::1", "fd12::1")) {
            assertTrue(ip, InetAddress.getByName(ip).isLocalDirectTarget(false))
        }
        for (ip in listOf("172.15.255.255", "172.32.0.1", "100.63.255.255", "100.128.0.1", "192.0.2.1",
            "127.0.0.1", "::1", "::", "2001:db8::1")) {
            assertFalse(ip, InetAddress.getByName(ip).isLocalDirectTarget(false))
        }
        assertTrue(InetAddress.getByName("2001:db8::1").isLocalDirectTarget(true))
        assertTrue(InetAddress.getByName("192.0.2.1").isLocalDirectTarget(true))
        assertFalse(InetAddress.getByName("127.0.0.1").isLocalDirectTarget(true))
        assertFalse(InetAddress.getByName("224.0.0.1").isLocalDirectTarget(true))
        assertFalse(InetAddress.getByName("::1").isLocalDirectTarget(true))
    }
}
