package org.netgo.client

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.InetAddresses
import android.net.NetworkCapabilities
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch

private fun mustAskForLocalNetwork(context: Context, literal: String): Boolean {
    if (Build.VERSION.SDK_INT < 37 || context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) ==
        PackageManager.PERMISSION_GRANTED) return false
    val address = InetAddresses.parseNumericAddress(literal)
    val manager = context.getSystemService(ConnectivityManager::class.java) ?: return false
    val network = manager.activeNetwork ?: return address.isLocalDirectTarget(false)
    val caps = manager.getNetworkCapabilities(network)
    if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true ||
        caps?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true) return false
    val onLink = manager.getLinkProperties(network)?.routes?.any {
        !it.isDefaultRoute && !it.hasGateway() && it.matches(address)
    } == true
    return address.isLocalDirectTarget(onLink)
}

@Composable internal fun DirectPanel(model: ClientViewModel) {
    val context = LocalContext.current
    val identityReady by DirectIdentityStore.ready.collectAsState()
    val identityLoading by DirectIdentityStore.loading.collectAsState()
    val identityStatus by DirectIdentityStore.status.collectAsState()
    val identityScope = rememberCoroutineScope()
    LaunchedEffect(context.applicationContext) {
        withContext(Dispatchers.IO) { DirectIdentityStore.initialize(context.applicationContext) }
    }
    val invite = model.directInvitation
    val idle = model.remote == null && model.pendingDirect == null
    var requested by remember(invite) { mutableIntStateOf(VIEW) }
    var denied by rememberSaveable { mutableStateOf(false) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val request = model.pendingDirect
        model.pendingDirect = null
        if (request != null) {
            denied = !granted
            if (granted) model.openDirect(context, request)
        }
    }
    Text("远程桌面 · 独立直连", style = MaterialTheme.typography.titleMedium)
    val address = remember(invite, identityReady) { if (!identityReady || invite.isEmpty()) null else NativeRemote.invitationAddressNative(invite) }
    OutlinedTextField(value = invite, enabled = idle, singleLine = true, modifier = Modifier.fillMaxWidth(),
        isError = invite.isNotEmpty() && address == null,
        onValueChange = { model.directInvitation = it.trim().take(129); denied = false },
        label = { Text("粘贴对方邀请，无需登录或 VPN") })
    Text(identityStatus, style = MaterialTheme.typography.bodySmall)
    if (!identityReady) {
        Button(enabled=!identityLoading,onClick={identityScope.launch {
            withContext(Dispatchers.IO) { DirectIdentityStore.initialize(context.applicationContext) }
        }}) { Text("重试设备身份") }
        return
    }
    val code = remember(identityReady) { NativeRemote.deviceCodeNative() }
    Text("本机设备码（重启后保持不变）", style = MaterialTheme.typography.labelMedium)
    SelectionContainer { Text(code, style = MaterialTheme.typography.bodySmall) }
    if (invite.isEmpty()) return
    if (address == null) {
        Text("邀请无效，请粘贴另一台设备的完整邀请。", color = MaterialTheme.colorScheme.error)
        return
    }
    Text("目标地址：$address", style = MaterialTheme.typography.bodySmall)
    ViewerPermissions(requested, idle) { requested = it }
    if (denied) Text("未连接。访问局域网主机需要附近设备权限，可在系统设置中允许后重试。", color = MaterialTheme.colorScheme.error)
    Button(enabled = idle && code.isNotEmpty(),
        onClick = {
            denied = false
            val request = DirectRequest(invite, requested)
            requested = VIEW
            if (Build.VERSION.SDK_INT >= 37 && mustAskForLocalNetwork(context, address)) {
                model.pendingDirect = request
                permission.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
            } else model.openDirect(context, request)
        }) { Text("直连桌面") }
}
