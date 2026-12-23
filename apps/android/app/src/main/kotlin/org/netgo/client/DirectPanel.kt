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
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext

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
    val invite = model.directInvitation
    val idle = model.remote == null && model.pendingDirect == null
    var viewOnly by rememberSaveable { mutableStateOf(true) }
    var audio by rememberSaveable { mutableStateOf(false) }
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
    val address = remember(invite) { if (invite.isEmpty()) null else NativeRemote.invitationAddressNative(invite) }
    OutlinedTextField(value = invite, enabled = idle, singleLine = true, modifier = Modifier.fillMaxWidth(),
        isError = invite.isNotEmpty() && address == null,
        onValueChange = { model.directInvitation = it.trim().take(129); denied = false },
        label = { Text("粘贴对方邀请，无需登录或 VPN") })
    if (invite.isEmpty()) return
    if (address == null) {
        Text("邀请无效，请粘贴另一台设备的完整邀请。", color = MaterialTheme.colorScheme.error)
        return
    }
    val code = remember { NativeRemote.deviceCodeNative() }
    Text("本次应用运行的设备码：$code", style = MaterialTheme.typography.bodySmall)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Checkbox(checked = viewOnly, onCheckedChange = { viewOnly = it }, enabled = idle)
        Text("仅观看")
        Checkbox(checked = audio, onCheckedChange = { audio = it }, enabled = idle)
        Text("播放对方声音")
    }
    if (!viewOnly) Text("将请求键鼠、文本剪贴板和交换目录文件权限。", style = MaterialTheme.typography.bodySmall)
    if (denied) Text("未连接。访问局域网主机需要附近设备权限，可在系统设置中允许后重试。", color = MaterialTheme.colorScheme.error)
    Button(enabled = idle && code.isNotEmpty(),
        onClick = {
            denied = false
            val request = DirectRequest(invite, viewOnly, audio)
            if (Build.VERSION.SDK_INT >= 37 && mustAskForLocalNetwork(context, address)) {
                model.pendingDirect = request
                permission.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
            } else model.openDirect(context, request)
        }) { Text("直连桌面") }
}
