package org.netgo.client

import kotlinx.coroutines.flow.MutableStateFlow

internal val viewerMessage = MutableStateFlow("")

// The direct viewer is independent of the site binding and its service lifecycle.
internal interface SiteControl {
    fun call(method: String, path: String, body: String, key: String, active: () -> Boolean): String
    fun sign(message: ByteArray): ByteArray
}
