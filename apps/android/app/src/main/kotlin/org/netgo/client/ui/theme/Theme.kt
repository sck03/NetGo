/*
 * Copyright 2026 The Android Open Source Project
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     https://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package org.netgo.client.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

private val Light = lightColorScheme(
    primary = Color(0xFF006957), onPrimary = Color.White,
    primaryContainer = Color(0xFFDFF3ED), onPrimaryContainer = Color(0xFF005345),
    secondary = Color(0xFF415E62), secondaryContainer = Color(0xFFE2EFEE),
    onSecondaryContainer = Color(0xFF233E42),
    background = Color(0xFFF5F6F7), onBackground = Color(0xFF18232B),
    surface = Color.White, onSurface = Color(0xFF18232B),
    surfaceContainer = Color(0xFFEFF3F4), surfaceVariant = Color(0xFFE5ECEC),
    onSurfaceVariant = Color(0xFF515F6C), outlineVariant = Color(0xFFD3DDDE),
    outline = Color(0xFF64757B)
)
private val Dark = darkColorScheme(
    primary = Color(0xFF6AE1C4), onPrimary = Color(0xFF09251E),
    primaryContainer = Color(0xFF153D35), onPrimaryContainer = Color(0xFFA2F2DB),
    secondary = Color(0xFFAECFD1), secondaryContainer = Color(0xFF2C4446),
    onSecondaryContainer = Color(0xFFCCEBEB),
    background = Color(0xFF14181B), onBackground = Color(0xFFF1F4F5),
    surface = Color(0xFF1D2328), onSurface = Color(0xFFF1F4F5),
    surfaceContainer = Color(0xFF232C31), surfaceVariant = Color(0xFF323E44),
    onSurfaceVariant = Color(0xFFB3C0C8), outlineVariant = Color(0xFF3C4950),
    outline = Color(0xFF91A2AB)
)

@Composable
fun NetGoTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) Dark else Light,
        typography = Typography, content = content)
}
