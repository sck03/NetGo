package org.netgo.client

import java.util.Locale

internal fun formatBytes(bytes: Long): String = when {
    bytes < 1024 -> "$bytes B"
    bytes < 1024 * 1024 -> String.format(Locale.getDefault(), "%.1f KiB", bytes / 1024.0)
    else -> String.format(Locale.getDefault(), "%.1f MiB", bytes / 1048576.0)
}
