package org.netgo.client

import android.app.Activity
import android.content.Intent
import android.net.VpnService
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.lifecycle.ViewModelProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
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
        ContextCompat.startForegroundService(this, Intent(this, NetGoVpnService::class.java).setAction("connect")
            .putExtra("site", value.site).putExtra("alias", value.alias).putExtra("password", value.password).putExtra("internet", value.internet).putExtra("replace", value.replace))
    }

    @Composable internal override fun ObserveSite() {
        val status by NetGoRuntime.status.collectAsState()
        val session = model.remote
        LaunchedEffect(session, status) {
            if (session != null && !session.direct && !status.remoteActiveFor(session.site)) model.closeSiteRemote()
        }
    }

    @Composable internal override fun SiteContent() {
        LaunchedEffect(Unit) {
            if (!model.siteRequested) {
                try {
                    startService(Intent(this@MainActivity, NetGoVpnService::class.java))
                    model.siteRequested = true
                } catch (_: IllegalStateException) {
                    NetGoRuntime.message.value = "网络服务启动失败，请返回前台后重新打开站点网络"
                }
            }
        }
        RemoteCard("站点连接", "使用管理员提供的站点和账号", Modifier.widthIn(max = 760.dp)) {
            SitePanel(model) { site, alias, password, internet, replace ->
                val request = ConnectionRequest(site, alias, password, internet, replace)
                val approval = VpnService.prepare(this@MainActivity)
                if (approval == null) startConnection(request) else {
                    model.pending = request
                    permission.launch(approval)
                }
            }
        }
    }
    override fun onStart() {
        super.onStart()
        NetGoRuntime.setVisible(true)
        if (model.siteRequested) startService(Intent(this, NetGoVpnService::class.java))
    }
    override fun onStop() {
        NetGoRuntime.setVisible(false)
        super.onStop()
    }
}
