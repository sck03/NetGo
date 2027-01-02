package org.netgo.client

import java.net.InetAddress
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DirectNetworkTest {
    @Test fun accessPasswordLimitCountsUtf8Bytes() {
        assertFalse(accessPasswordTooLong(""))
        assertFalse(accessPasswordTooLong("a".repeat(ClientContract.maxAccessPasswordBytes)))
        assertTrue(accessPasswordTooLong("a".repeat(ClientContract.maxAccessPasswordBytes + 1)))
        assertFalse(accessPasswordTooLong("远".repeat(85) + "x"))
        assertTrue(accessPasswordTooLong("远".repeat(86)))
        assertFalse(accessPasswordTooLong("😀".repeat(64)))
        assertTrue(accessPasswordTooLong("😀".repeat(65)))
    }

    @Test fun latePermissionCannotStartAfterLockOrConsumeAnotherSecret() {
        val model = ClientViewModel()
        val request = DirectRequest("fixture")
        model.editDirect(request)
        val first = byteArrayOf(1, 2)
        assertTrue(model.beginDirect(request, first))
        model.cancelDirectPermission()
        assertTrue(first.all { it == 0.toByte() })
        val second = byteArrayOf(3, 4)
        assertFalse(model.beginDirect(request, second))
        assertTrue(second.all { it == 0.toByte() })
        model.finishDirectPermission(true) { _, _ -> error("stale permission") }
        assertTrue(model.pendingDirect == null)
        val denied = byteArrayOf(5)
        assertTrue(model.beginDirect(request, denied))
        model.finishDirectPermission(false) { _, _ -> error("denied permission") }
        assertTrue(denied[0] == 0.toByte() && model.directPermissionDenied)
        assertTrue(model.beginDirect(request, byteArrayOf()))
        var started = 0
        repeat(2) { model.finishDirectPermission(true) { original, secret ->
            assertTrue(original == request && secret.isEmpty())
            started++
        } }
        assertTrue(started == 1)
    }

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
