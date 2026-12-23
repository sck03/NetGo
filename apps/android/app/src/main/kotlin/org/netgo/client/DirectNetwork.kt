package org.netgo.client

import java.net.Inet4Address
import java.net.InetAddress

// The invitation uses unicast IP literals. Never resolve a hostname just to decide
// whether to show a permission prompt. Android makes the final routing decision.
internal fun InetAddress.isLocalDirectTarget(onLink: Boolean): Boolean {
    if (isAnyLocalAddress || isLoopbackAddress || isMulticastAddress) return false
    if (isLinkLocalAddress || isSiteLocalAddress) return true
    val bytes = address
    return if (this is Inet4Address) {
        bytes[0].toInt() == 100 && (bytes[1].toInt() and 0xc0) == 0x40 // 100.64.0.0/10
    } else {
        onLink || (bytes[0].toInt() and 0xfe) == 0xfc // fc00::/7
    }
}
