package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

@Composable internal fun RemoteInputSettings(settings: RemoteInputPreferences) {
    Text("触控板指针速度 · ${(settings.pointerSensitivity * 100).toInt()}%", style = MaterialTheme.typography.labelMedium)
    Slider(value = settings.pointerSensitivity, onValueChange = { settings.pointerSensitivity = it },
        onValueChangeFinished = settings::save, valueRange = 0.5f..2f, modifier = Modifier.fillMaxWidth())
    Text("滚轮速度 · ${(settings.scrollSensitivity * 100).toInt()}%", style = MaterialTheme.typography.labelMedium)
    Slider(value = settings.scrollSensitivity, onValueChange = { settings.scrollSensitivity = it },
        onValueChangeFinished = settings::save, valueRange = 0.5f..2f, modifier = Modifier.fillMaxWidth())
    TextButton(onClick = settings::reset) { Text("恢复默认速度") }
}
