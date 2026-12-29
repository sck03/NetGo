package org.netgo.client

import android.app.Activity
import android.content.Intent
import android.net.VpnService
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.lifecycle.ViewModelProvider
import androidx.core.content.ContextCompat

class MainActivity : ViewerActivity() {
    internal override val hasSite = true
    internal override val model by lazy { ViewModelProvider(this)[SiteViewModel::class.java] }
    private val permission = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        val request = model.pending; model.pending = null
        if (it.resultCode == Activity.RESULT_OK && request != null && request.site == NetGoRuntime.selectedSite) startConnection(request)
        else NetGoRuntime.message.value = "VPN 授权已取消"
    }
    private fun startConnection(value: ConnectionRequest) {
        val token = NetGoRuntime.stage(value)
        try {
            ContextCompat.startForegroundService(this, Intent(this, NetGoVpnService::class.java)
                .setAction("connect").putExtra("request", token))
        } catch (_: IllegalStateException) {
            NetGoRuntime.takeRequest(token)
            NetGoRuntime.message.value = "系统未允许启动 VPN，请在前台重试"
        }
    }

    @Composable internal override fun ObserveSite() {
        val status by NetGoRuntime.status.collectAsState()
        val session = model.remote
        val access = status.directoryAccess()
        val active = session != null && status.remoteActiveFor(session.site)
        LaunchedEffect(session, session?.phase, access, active) {
            model.observe(session, access, active)
        }
    }

    @Composable internal override fun DeviceContent(openNetwork: () -> Unit) {
        SiteDevices(model, openNetwork)
    }

    @Composable internal override fun SiteContent() {
        SitePanel(model) { request ->
            val approval = VpnService.prepare(this@MainActivity)
            if (approval == null) startConnection(request) else {
                model.pending = request
                permission.launch(approval)
            }
        }
    }
    override fun onStart() {
        super.onStart()
        NetGoRuntime.setVisible(true)
        try {
            startService(Intent(this, NetGoVpnService::class.java))
        } catch (_: IllegalStateException) {
            NetGoRuntime.message.value = "网络服务未启动，请返回前台后重试"
        }
    }
    override fun onStop() {
        NetGoRuntime.setVisible(false)
        super.onStop()
    }
}
