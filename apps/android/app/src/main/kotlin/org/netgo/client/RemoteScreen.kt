package org.netgo.client

import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable internal fun RemoteScreen(state: RemoteSessionState, onClose: () -> Unit) = with(state) {
    val displayHeight = LocalConfiguration.current.screenHeightDp.dp * 0.6f
    var input by remember(site, host) { mutableStateOf(TextFieldValue()) }
    val textLimit = remember { NativeRemote.textLimitNative() }
    var showFiles by remember { mutableStateOf(false) }
    val activity = androidx.compose.ui.platform.LocalContext.current as MainActivity
    val export=rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        activity.documentPickerActive = false
        val file=downloaded
        if(uri!=null && file!=null) scope.launch { exporting=true; downloads.exporting(); try { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { context.contentResolver.openOutputStream(uri,"w")!!.use { out -> file.inputStream().use { it.copyTo(out,32768) } };file.delete() };downloaded=null;NetGoRuntime.message.value="文件已导出" } catch(_:Exception) { NetGoRuntime.message.value="文件导出失败，可重试" } finally { downloads.exported(); exporting=false } }
    }
    val upload=rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        activity.documentPickerActive = false
        if (uri != null && !importing && uploadPath == null) scope.launch {
            importing = true
            try {
                stageRemoteUpload(context, uri) { file, name ->
                    uploadPath = file
                    pendingTransfer = JSONObject().put("action", "upload").put("path", file.absolutePath).put("name", name)
                }
            } catch (cancelled: kotlinx.coroutines.CancellationException) {
                throw cancelled
            } catch (_: InvalidRemoteFileName) {
                NetGoRuntime.message.value = "文件名不受支持，请缩短或重命名后重试；不能以点开头或包含特殊字符"
            } catch (_: Exception) {
                NetGoRuntime.message.value = "无法读取文件，单文件上限 1 GiB"
            } finally { importing = false }
        }
    }
    LaunchedEffect(remote,pendingTransfer) {
        val value=pendingTransfer;val session=remote
        if(value!=null && session!=null) {
            repeat(200) {
                if(session.capabilities!=0) {
                    if(session.command(value)) {
                        if(value.optString("action")=="upload") uploadOwner=session
                    } else { uploadPath?.delete();uploadPath=null }
                    pendingTransfer=null
                    return@LaunchedEffect
                }
                kotlinx.coroutines.delay(50)
            }
            pendingTransfer=null;uploadPath?.delete();uploadPath=null
            NetGoRuntime.message.value="传输未开始，连接尚未就绪，请重试"
        }
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        AndroidView(modifier = Modifier.width(minOf(maxWidth, displayHeight * videoRatio)).aspectRatio(videoRatio).align(Alignment.Center), onRelease = { it.release() }, factory = { viewContext ->
            RemoteDisplay(viewContext, state)
        })
    }
    OutlinedTextField(input, enabled = capabilities and 2 != 0, onValueChange = { value ->
        input = value
    }, isError = input.text.toByteArray(Charsets.UTF_8).size > textLimit,
       label = { Text("发送文字（每次最多 $textLimit UTF-8 字节）") }, modifier = Modifier.fillMaxWidth())
    OutlinedButton(enabled = capabilities and 2 != 0 && input.composition == null && input.text.isNotEmpty() && input.text.toByteArray(Charsets.UTF_8).size <= textLimit, onClick = {
        if (remote?.send(JSONObject().put("type", "text").put("text", input.text)) == true) input = TextFieldValue()
        else NetGoRuntime.message.value = "文字尚未发送，连接或输入队列繁忙，请重试"
    }) { Text("发送文字") }
    RemoteInputBar(remote, capabilities and 2 != 0)
    Row(horizontalArrangement=Arrangement.spacedBy(8.dp)) {
        OutlinedButton(enabled=capabilities and 8 != 0,onClick={val manager=context.getSystemService(android.content.ClipboardManager::class.java);val text=manager.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString() ?: "";remote?.command(JSONObject().put("action","clipboard.set").put("text",text))}) { Text("发送剪贴板") }
        OutlinedButton(enabled=capabilities and 8 != 0,onClick={remote?.command(JSONObject().put("action","clipboard.get"))}) { Text("获取剪贴板") }
    }
    Row(horizontalArrangement=Arrangement.spacedBy(8.dp)) {
        OutlinedButton(enabled=capabilities and 16 != 0 && uploadPath==null && pendingTransfer==null,onClick={activity.openDocument { upload.launch(arrayOf("*/*")) }}) { Text("上传文件") }
        Box { OutlinedButton(enabled=capabilities and 32 != 0 && downloaded==null && !downloadPending,onClick={remote?.command(JSONObject().put("action","file.list"));showFiles=true}) { Text("下载文件") };DropdownMenu(showFiles,onDismissRequest={showFiles=false}) { files.forEach { name -> DropdownMenuItem(text={Text(name)},onClick={showFiles=false;runCatching { val file=downloads.destination(name);downloadPending=remote?.command(JSONObject().put("action","download").put("name",name).put("path",file.absolutePath))==true }.onFailure { NetGoRuntime.message.value="无法准备下载文件" }}) } } }
        OutlinedButton(onClick={remote?.command(JSONObject().put("action","cancel"));if(pendingTransfer!=null){uploadPath?.delete();uploadPath=null};pendingTransfer=null}) { Text("取消传输") }
    }
    downloaded?.let { file -> OutlinedButton(enabled=!exporting,onClick={activity.openDocument { export.launch(file.name) }}) { Text("导出已下载文件") }; OutlinedButton(enabled=!exporting,onClick={file.delete();downloaded=null}) { Text("丢弃下载") } }
    OutlinedButton(onClick = onClose) { Text("结束远程桌面") }
}
