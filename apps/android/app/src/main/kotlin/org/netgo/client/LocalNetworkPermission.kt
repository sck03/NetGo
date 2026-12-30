package org.netgo.client

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.InetAddresses
import android.net.NetworkCapabilities
import android.os.Build

internal fun requiresLocalNetworkPermission(context: Context): Boolean =
    Build.VERSION.SDK_INT >= 37 && context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) !=
        PackageManager.PERMISSION_GRANTED

internal const val localNetworkPermissionDenied =
    "未连接。访问局域网站点或设备需要附近设备权限，请在系统设置中允许后重试。"

internal fun mustAskForLocalNetwork(context: Context, literal: String): Boolean {
    if (!requiresLocalNetworkPermission(context)) return false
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
