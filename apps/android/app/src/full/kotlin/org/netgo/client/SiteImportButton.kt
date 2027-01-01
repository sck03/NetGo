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
import java.security.MessageDigest
import org.json.JSONObject

private const val MAX_PROFILE = ClientContract.maxProfileBytes
private data class Preview(val id: String, val raw: String, val details: String, val changed: Boolean = false)

private fun preview(raw: String): Preview {
    if (raw.toByteArray().size > MAX_PROFILE) error("profile_too_large")
    val item = JSONObject(raw)
    val id = item.getString("ID")
    val origin = item.getString("Origin")
    val name = item.getString("Name")
    require(item.getInt("Protocol") == ClientContract.protocolVersion && origin.startsWith("https://") && id.isNotBlank() && name.isNotBlank())
    val ca = item.getString("CA")
    val fingerprint = MessageDigest.getInstance("SHA-256").digest(ca.toByteArray())
        .joinToString("") { "%02x".format(it) }
    return Preview(id, raw, "$name · 版本 ${item.getLong("ConfigRevision")}\n$origin\n\nCA SHA-256\n$fingerprint")
}

private fun readProfile(stream: InputStream): String {
    val bytes = ByteArray(MAX_PROFILE + 1)
    var size = 0
    while (size < bytes.size) {
        val count = stream.read(bytes, size, bytes.size - size)
        if (count < 0) return bytes.decodeToString(endIndex = size, throwOnInvalidSequence = true)
        require(count > 0)
        size += count
    }
    error("profile_too_large")
}

@Composable internal fun SiteImportButton(onImported: (String) -> Unit) {
    val resolver = LocalContext.current.contentResolver
    val scope = rememberCoroutineScope()
    var pending by remember { mutableStateOf<Preview?>(null) }
    var paste by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }

    fun submit(action: suspend () -> Unit) {
        busy = true
        scope.launch {
            try {
                action()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                NetGoRuntime.message.value = when (error.message) {
                    "profile_revision_rollback" -> "配置版本过旧，请从服务器重新导出"
                    "profile_too_large" -> "站点配置不能超过 1 MiB"
                    "profile_revision_conflict" -> "同一版本的站点配置不一致"
                    "disconnect_before_import" -> "请先断开站点连接，再导入配置"
                    else -> "无法导入站点，请检查配置文件及客户端状态"
                }
            } finally {
                busy = false
            }
        }
    }

    val importer = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) submit {
            pending = withContext(Dispatchers.IO) {
                preview(requireNotNull(resolver.openInputStream(uri)).use(::readProfile))
            }
        }
    }
    OutlinedButton(enabled = !busy, onClick = { importer.launch(arrayOf("application/json", "text/plain")) }) {
        Text(if (busy) "正在处理…" else "文件导入")
    }
    TextButton(enabled = !busy, onClick = { paste = "" }) { Text("粘贴配置") }
    paste?.let { draft ->
        AlertDialog(onDismissRequest = { paste = null }, title = { Text("粘贴站点配置") },
            text = { OutlinedTextField(draft, { paste = it }, minLines = 4, maxLines = 8, label = { Text("JSON · 最大 1 MiB") }) },
            confirmButton = { TextButton(enabled = draft.isNotBlank(), onClick = {
                paste = null
                submit { pending = withContext(Dispatchers.Default) { preview(draft) } }
            }) { Text("检查配置") } },
            dismissButton = { TextButton(onClick = { paste = null }) { Text("取消") } })
    }
    pending?.let { item ->
        AlertDialog(onDismissRequest = { pending = null },
            title = { Text(if (item.changed) "请重新核对站点地址和证书" else "核对站点配置") },
            text = { Text(if (item.changed) "请向管理员核实新的地址和证书指纹。\n\n${item.details}" else item.details) },
            confirmButton = { TextButton(onClick = {
                pending = null
                submit {
                    if (NetGoRuntime.importProfile(item.raw, item.changed)) onImported(item.id)
                    else pending = item.copy(changed = true)
                }
            }) { Text(if (item.changed) "信任并更新" else "导入") } },
            dismissButton = { TextButton(onClick = { pending = null }) { Text("取消") } })
    }
}
