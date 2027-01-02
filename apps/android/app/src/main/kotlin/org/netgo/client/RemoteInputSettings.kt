package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Modifier

@Composable private fun SpeedSlider(value: Float, save: () -> Unit, update: (Float) -> Unit) {
    val state = rememberSliderState(value, 0, 0.5f..2f)
    SideEffect { state.value = value }
    Slider(state = state, onValueChange = { state.value = it; update(it) },
        onValueChangeFinished = save, modifier = Modifier.fillMaxWidth())
}

@Composable internal fun RemoteInputSettings(settings: RemoteInputPreferences) {
    Text("触控板指针速度 · ${(settings.pointerSensitivity * 100).toInt()}%", style = MaterialTheme.typography.labelMedium)
    SpeedSlider(settings.pointerSensitivity, settings::save) { settings.pointerSensitivity = it }
    Text("滚轮速度 · ${(settings.scrollSensitivity * 100).toInt()}%", style = MaterialTheme.typography.labelMedium)
    SpeedSlider(settings.scrollSensitivity, settings::save) { settings.scrollSensitivity = it }
    TextButton(onClick = settings::reset) { Text("恢复默认速度") }
}
