package org.netgo.client

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.InputStream

private fun readProfile(stream: InputStream): String {
    val bytes = ByteArray(65536 + 1)
    var size = 0
    while (size < bytes.size) {
        val count = stream.read(bytes, size, bytes.size - size)
        if (count < 0) return String(bytes, 0, size, Charsets.UTF_8)
        require(count > 0)
        size += count
    }
    error("profile_too_large")
}

@Composable internal fun SiteImportButton() {
    val resolver = LocalContext.current.contentResolver
    val scope = rememberCoroutineScope()
    var pending by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }

    fun submit(approved: Boolean, load: suspend () -> String) {
        busy = true
        scope.launch {
            try {
                val profile = load()
                if (!NetGoRuntime.importProfile(profile, approved)) pending = profile
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                NetGoRuntime.message.value = when (error.message) {
                    "profile_revision_stale", "site_trust_changed_use_new_id" -> "配置版本过旧，请从服务器重新导出"
                    "profile_too_large" -> "站点文件不能超过 64 KiB"
                    "profile_revision_conflict" -> "同一版本的站点配置不一致"
                    "disconnect before importing site" -> "请先断开站点连接，再导入配置"
                    else -> "无法导入站点，请检查配置文件及客户端状态"
                }
            } finally {
                busy = false
            }
        }
    }

    val importer = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) submit(false) {
            withContext(Dispatchers.IO) { requireNotNull(resolver.openInputStream(uri)).use(::readProfile) }
        }
    }
    OutlinedButton(enabled = !busy, onClick = { importer.launch(arrayOf("application/json", "text/plain")) }) {
        Text(if (busy) "正在导入…" else "导入站点")
    }
    pending?.let { profile ->
        AlertDialog(onDismissRequest = { pending = null }, title = { Text("确认新的站点身份") },
            text = { Text("文件更改了主机名或证书。请确认它来自你的服务器管理员后继续。") },
            confirmButton = { TextButton(onClick = { pending = null; submit(true) { profile } }) { Text("确认导入") } },
            dismissButton = { TextButton(onClick = { pending = null }) { Text("取消") } })
    }
}
