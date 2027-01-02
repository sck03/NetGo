package org.netgo.client

import android.Manifest
import androidx.activity.result.contract.ActivityResultContracts
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.lifecycle.ViewModelProvider
import androidx.core.content.ContextCompat
import org.netgo.client.ui.theme.NetGoTheme

open class ViewerActivity : ComponentActivity(), DocumentPicker {
    internal open val model by lazy { ViewModelProvider(this)[ClientViewModel::class.java] }
    // Register independently of the list item. Scrolling, rotation or a change
    // in the site directory can dispose the invitation card during the prompt.
    private val directPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        model.finishDirectPermission(this, granted)
    }

    internal fun connectDirect(request: DirectRequest, secret: ByteArray) {
        val address = NativeRemote.invitationAddressNative(request.invite)
        if (address == null) {
            secret.fill(0)
            return
        }
        if (!model.beginDirect(request, secret)) return
        if (mustAskForLocalNetwork(this, address)) {
            try {
                directPermission.launch(Manifest.permission.ACCESS_LOCAL_NETWORK)
            } catch (_: IllegalStateException) {
                model.finishDirectPermission(this, false)
            }
        } else model.finishDirectPermission(this, true)
    }

    private val lifecycleHandler = Handler(Looper.getMainLooper())
    private var pickerTimeout: Runnable? = null
    private var resumed = false
    private val screenOff = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_SCREEN_OFF) {
                clearPickerTimeout()
                model.cancelDirectPermission()
                model.remote?.stopForBackground()
            }
        }
    }

    internal open val hasSite = false
    @Composable internal open fun ObserveSite() {}
    @Composable internal open fun SiteContent() {}
    @Composable internal open fun DeviceContent(openNetwork: () -> Unit) {
        ClientPage { InvitationCard(model, ::connectDirect) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        ContextCompat.registerReceiver(this, screenOff, IntentFilter(Intent.ACTION_SCREEN_OFF), ContextCompat.RECEIVER_NOT_EXPORTED)
        // A picker can outlive Activity recreation; inherit its original budget.
        if (model.documentPickerActive && model.documentPickerDeadline != 0L) schedulePickerTimeout()
        setContent {
            NetGoTheme {
                ObserveSite()
                ClientScreen(model, this@ViewerActivity, hasSite, { open -> DeviceContent(open) }) { SiteContent() }
            }
        }
    }
    override var documentPickerActive: Boolean
        get() = model.documentPickerActive
        set(value) {
            model.documentPickerActive = value
            if (!value) clearPickerTimeout()
        }
    override fun openDocument(launch: () -> Unit) {
        documentPickerActive = true
        model.remote?.releaseInput()
        try { launch() } catch (e: Exception) { documentPickerActive = false; throw e }
    }
    override fun onResume() {
        super.onResume()
        resumed = true
        clearPickerTimeout()
        model.remote?.setForeground(true)
    }
    override fun onPause() {
        resumed = false
        model.remote?.setForeground(false)
        super.onPause()
    }
    override fun onStop() {
        if (!isChangingConfigurations) model.cancelDirectPermission()
        // We cannot observe Home pressed from the external picker. Bound that
        // exception to two minutes; screen-off still stops it immediately.
        if (documentPickerActive) schedulePickerTimeout()
        else if (!isChangingConfigurations) model.remote?.stopForBackground()
        super.onStop()
    }
    override fun onDestroy() {
        cancelPickerCallback()
        if (!isChangingConfigurations) model.documentPickerDeadline = 0L
        unregisterReceiver(screenOff)
        super.onDestroy()
    }

    private fun schedulePickerTimeout() {
        cancelPickerCallback()
        val session = model.remote?.takeUnless { it.finished } ?: return
        val deadline = model.documentPickerDeadline.takeIf { it != 0L }
            ?: (SystemClock.elapsedRealtime() + 120_000L).also { model.documentPickerDeadline = it }
        val callback = Runnable {
            pickerTimeout = null
            if (!resumed && documentPickerActive && model.remote === session && !session.finished) {
                model.documentPickerDeadline = 0L
                session.stopForBackground("选择文件时间过长，远控已停止。可重新连接后再选择文件。")
            }
        }
        pickerTimeout = callback
        lifecycleHandler.postDelayed(callback, (deadline - SystemClock.elapsedRealtime()).coerceAtLeast(0L))
    }

    private fun cancelPickerCallback() {
        pickerTimeout?.let { lifecycleHandler.removeCallbacks(it) }
        pickerTimeout = null
    }

    private fun clearPickerTimeout() {
        cancelPickerCallback()
        model.documentPickerDeadline = 0L
    }
}
