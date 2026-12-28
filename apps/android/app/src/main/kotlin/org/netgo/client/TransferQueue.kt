package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.json.JSONObject

internal data class TransferRow(
    val id: Long, val name: String, val upload: Boolean, val progress: TransferProgress,
    val queued: Boolean, val done: Boolean, val error: String
)

// IDs are scoped to one viewer. Retain its latest results without retaining native handles or paths.
internal class TransferQueue {
    val rows = mutableStateListOf<TransferRow>()

    fun receive(value: JSONObject) {
        val id = value.optLong("transfer_id")
        if (id <= 0) return
        val progress = runCatching { TransferProgress.parse(value) }.getOrNull() ?: return
        val row = TransferRow(id, value.optString("name"), value.optString("action") == "upload", progress,
            value.optBoolean("queued"), value.optBoolean("done"), value.optString("error"))
        val index = rows.indexOfFirst { it.id == id }
        if (index < 0) rows.add(0, row)
        else if (!rows[index].done) rows[index] = row
        if (rows.size > 24) rows.indexOfLast { it.done }.takeIf { it >= 0 }?.let { rows.removeAt(it) }
    }

    fun drain() {
        for (index in rows.indices) {
            val row = rows[index]
            if (!row.done) rows[index] = row.copy(done = true, error = "remote_transfer_cancelled")
        }
    }
}

@Composable internal fun TransferRows(queue: TransferQueue, cancel: ((Long) -> Unit)? = null) {
    for (row in queue.rows) key(row.id) {
        val progress = row.progress
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text((if (row.upload) "上传 · " else "下载 · ") + row.name, style = MaterialTheme.typography.titleSmall)
            val summary = when {
                row.error.isNotEmpty() -> remoteAccessMessage(row.error)
                row.done -> "已完成 · " + formatBytes(progress.size)
                row.queued -> "排队中"
                else -> formatBytes(progress.bytes) + " / " + formatBytes(progress.size) +
                    " · " + formatBytes(progress.bytesPerSecond) + "/s" +
                    (progress.etaSeconds?.let { " · 约 $it 秒" } ?: "")
            }
            Text(summary, style = MaterialTheme.typography.bodySmall)
            if (!row.done && cancel != null) {
                if (progress.size > 0) LinearProgressIndicator(
                    progress = { (progress.bytes.toFloat() / progress.size).coerceIn(0f, 1f) },
                    modifier = Modifier.fillMaxWidth())
                TextButton(onClick = { cancel(row.id) }) { Text("取消此任务") }
            }
        }
    }
    if (queue.rows.any { it.done }) TextButton(onClick = { queue.rows.removeAll { it.done } }) { Text("清除已结束任务") }
}
