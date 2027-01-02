package org.netgo.client

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.io.File

@Composable internal fun RemoteDownloadsView(store: RemoteDownloads, picker: DocumentPicker) {
    val files by store.items.collectAsState()
    val notice by store.notice.collectAsState()
    val busy by store.busy.collectAsState()
    var expanded by rememberSaveable { mutableStateOf(false) }
    var count by rememberSaveable { mutableIntStateOf(10) }
    var exportPath by rememberSaveable { mutableStateOf<String?>(null) }
    var deleting by remember { mutableStateOf<File?>(null) }
    val export = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        picker.documentPickerActive = false
        val path = exportPath
        exportPath = null
        if (uri != null && path != null) store.export(File(path), uri)
    }
    if (notice.isNotBlank()) Text(notice, style = MaterialTheme.typography.bodySmall)
    if (files.isNotEmpty()) Card(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButton(onClick = { expanded = !expanded }) { Text("已下载文件（${files.size}）${if (expanded) "收起" else "展开"}") }
            if (expanded) {
                Text("退出远控后仍保留；导出成功后释放应用内空间。")
                files.take(count).forEach { item ->
                    Text("${item.file.name} · ${formatBytes(item.bytes)}")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(enabled = !busy && exportPath == null, onClick = {
                            exportPath = item.file.absolutePath
                            picker.openDocument { export.launch(item.file.name) }
                        }) { Text("导出") }
                        TextButton(enabled = !busy && exportPath == null, onClick = { deleting = item.file }) { Text("删除") }
                    }
                }
                if (files.size > count) TextButton(onClick = { count += 10 }) { Text("显示更多") }
            }
        }
    }
    else Text("没有已下载的文件。连接电脑并获得下载权限后，可在会话工具中下载。")
    deleting?.let { file -> AlertDialog(onDismissRequest = { deleting = null },
        title = { Text("删除下载文件？") }, text = { Text(file.name) },
        confirmButton = { TextButton(onClick = { store.discard(file); deleting = null }) { Text("删除") } },
        dismissButton = { TextButton(onClick = { deleting = null }) { Text("取消") } }) }
}
