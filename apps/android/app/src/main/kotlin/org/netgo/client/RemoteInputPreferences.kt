package org.netgo.client

import android.content.Context
import androidx.compose.runtime.*

// Only local input preferences survive sessions. Authorization and remote
// connection targets remain owned by RemoteSessionState.
internal class RemoteInputPreferences(context: Context) {
    private val storage = context.applicationContext.getSharedPreferences("remote-input", Context.MODE_PRIVATE)
    var trackpad by mutableStateOf(storage.getBoolean("trackpad", false))
    var pointerSensitivity by mutableFloatStateOf(normalize(storage.getFloat("pointer", 1f)))
    var scrollSensitivity by mutableFloatStateOf(normalize(storage.getFloat("scroll", 1f)))

    fun save() {
        storage.edit().putBoolean("trackpad", trackpad)
            .putFloat("pointer", normalize(pointerSensitivity))
            .putFloat("scroll", normalize(scrollSensitivity)).apply()
    }

    fun reset() {
        pointerSensitivity = 1f
        scrollSensitivity = 1f
        save()
    }

    private fun normalize(value: Float) = if (value.isFinite()) value.coerceIn(0.5f, 2f) else 1f
}
