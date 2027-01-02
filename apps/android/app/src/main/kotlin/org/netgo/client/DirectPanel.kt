package org.netgo.client

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.Alignment
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.ui.unit.dp
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch

internal fun accessPasswordTooLong(text: CharSequence): Boolean {
    val limit = ClientContract.maxAccessPasswordBytes
    if (text.length <= limit / 3) return false
    if (text.length > limit) return true
    val bytes = text.toString().encodeToByteArray()
    bytes.fill(0)
    return bytes.size > limit
}

@Composable internal fun InvitationCard(model: ClientViewModel, onConnect: (DirectRequest, ByteArray) -> Unit) {
    RemoteCard("连接远程电脑") { DirectPanel(model, onConnect) }
}

@Composable private fun DirectPanel(model: ClientViewModel, onConnect: (DirectRequest, ByteArray) -> Unit) {
    val context = LocalContext.current
    val identityReady by DirectIdentityStore.ready.collectAsState()
    val identityLoading by DirectIdentityStore.loading.collectAsState()
    val identityStatus by DirectIdentityStore.status.collectAsState()
    val identityScope = rememberCoroutineScope()
    LaunchedEffect(context.applicationContext) {
        withContext(Dispatchers.IO) { DirectIdentityStore.initialize(context.applicationContext) }
    }
    val request = model.directDraft
    val invite = request.invite
    val password = remember(invite) { TextFieldState() }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { password.clearText() }
    val tooLong by remember(password) { derivedStateOf { accessPasswordTooLong(password.text) } }
    val idle = model.remote == null && model.pendingDirect == null
    val address = remember(invite, identityReady) { if (!identityReady || invite.isEmpty()) null else NativeRemote.invitationAddressNative(invite) }
    fun connect() {
        if (idle && address != null && !tooLong) {
            val secret = password.text.toString().encodeToByteArray()
            password.clearText()
            onConnect(request, secret)
        }
    }
    OutlinedTextField(value = invite, enabled = idle, singleLine = true, modifier = Modifier.fillMaxWidth(),
        isError = identityReady && invite.isNotEmpty() && address == null,
        onValueChange = {
            val normalized = it.trim().take(129)
            if (normalized != invite) model.editDirect(
                model.recentDirect.firstOrNull { it.invite == normalized } ?: DirectRequest(normalized)
            )
        },
        label = { Text("粘贴对方的完整邀请") },
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { connect() }),
        trailingIcon = if (invite.isNotEmpty() && idle) {
            { TextButton(onClick = { model.editDirect(DirectRequest()) }) { Text("清空") } }
        } else null)
    if (!identityReady) {
        Text(identityStatus, style = MaterialTheme.typography.bodyMedium)
        Button(enabled=!identityLoading,onClick={identityScope.launch {
            withContext(Dispatchers.IO) { DirectIdentityStore.initialize(context.applicationContext) }
        }}) { Text("重试设备身份") }
        return
    }
    when {
        invite.isEmpty() -> Text("请对方在「共享本机」中开启共享并复制邀请，无需站点账号。",
            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        address == null -> Text("邀请无效，请粘贴另一台设备的完整邀请。", color = MaterialTheme.colorScheme.error)
        else -> {
            Text("连接目标  $address", style = MaterialTheme.typography.titleMedium)
            Text("请核对设备码  ${invite.substringAfterLast('@').take(12)}…", style = MaterialTheme.typography.bodySmall)
            OutlinedSecureTextField(state = password, enabled = idle, isError = tooLong, modifier = Modifier.fillMaxWidth(),
                label = { Text("访问密码（可选，仅本次连接）") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                onKeyboardAction = { connect() })
            if (tooLong) Text(remoteAccessMessage("remote_password_too_long"), color = MaterialTheme.colorScheme.error)
            ViewerPermissions(request.capabilities, idle) { model.editDirect(request.copy(capabilities = it)) }
            if (model.directPermissionDenied) Text(localNetworkPermissionDenied, color = MaterialTheme.colorScheme.error)
            Button(modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp), enabled = idle && !tooLong, onClick = { connect() }) {
                Text(if (idle) "连接远程桌面" else "等待授权")
            }
        }
    }
    if (invite.isEmpty() && model.recentDirect.isNotEmpty()) {
        HorizontalDivider()
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("最近直连 · 仅本次运行", Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
            TextButton(onClick = model::clearRecentDirect) { Text("清空记录") }
        }
        for (recent in model.recentDirect) {
            val host = remember(recent) { NativeRemote.invitationAddressNative(recent.invite) } ?: continue
            OutlinedButton(onClick = { model.editDirect(recent) }, enabled = idle, modifier = Modifier.fillMaxWidth()) {
                Text("填入邀请  $host")
            }
        }
    }
}
