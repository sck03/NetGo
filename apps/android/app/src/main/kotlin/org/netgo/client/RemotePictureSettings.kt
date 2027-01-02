package org.netgo.client

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier

internal val pictureQualityLabels = listOf("自动", "流畅", "均衡", "高清", "高帧率")

internal typealias RemotePicture = PictureSettings

@Composable internal fun RemotePictureSettings(state: RemoteSessionState) {
    val settings = state.picture
    var qualityMenu by remember { mutableStateOf(false) }
    var displayMenu by remember { mutableStateOf(false) }
    Column {
        OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = settings != null && !state.picturePending && !state.switching,
            onClick = { qualityMenu = true }) {
            Text(if (state.picturePending) "正在调整画面…" else "画面质量 · ${pictureQualityLabels.getOrNull(settings?.quality ?: -1) ?: "等待连接"}")
        }
        DropdownMenu(expanded = qualityMenu, onDismissRequest = { qualityMenu = false }) {
            pictureQualityLabels.forEachIndexed { quality, label ->
                DropdownMenuItem(text = { Text(label) }, onClick = {
                    qualityMenu = false; state.configurePicture(quality = quality)
                })
            }
        }
        if (settings?.quality == 0) Text("自动调节 · 当前${pictureQualityLabels.getOrNull(settings.activeQuality) ?: "均衡"}",
            style = MaterialTheme.typography.labelSmall)
        if (settings?.canSwitchDisplay == true && settings.displays.size > 1 && state.capabilities and ClientContract.input != 0) {
            OutlinedButton(modifier = Modifier.fillMaxWidth(), enabled = !state.picturePending && state.inputReady,
                onClick = { displayMenu = true }) { Text(if (state.switching) "正在切换屏幕…" else "当前屏幕 · ${settings.displays.indexOfFirst { it.id == settings.display } + 1}") }
            DropdownMenu(expanded = displayMenu, onDismissRequest = { displayMenu = false }) {
                settings.displays.forEachIndexed { index, display ->
                    DropdownMenuItem(enabled = display.id != settings.display, text = { Text("${if (display.id == settings.display) "✓ " else ""}屏幕 ${index + 1} · ${display.width}×${display.height}") },
                        onClick = { displayMenu = false; state.configurePicture(display = display.id) })
                }
            }
        }
    }
}
