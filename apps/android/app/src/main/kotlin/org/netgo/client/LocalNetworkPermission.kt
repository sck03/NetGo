package org.netgo.client

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build

internal fun requiresLocalNetworkPermission(context: Context): Boolean =
    Build.VERSION.SDK_INT >= 37 && context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) !=
        PackageManager.PERMISSION_GRANTED

internal const val localNetworkPermissionDenied =
    "未连接。访问局域网站点或设备需要附近设备权限，请在系统设置中允许后重试。"
