package org.netgo.client

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.lifecycle.ViewModelProvider
import org.netgo.client.ui.theme.NetGoTheme

open class ViewerActivity : ComponentActivity(), DocumentPicker {
    internal open val model by lazy { ViewModelProvider(this)[ClientViewModel::class.java] }

    internal open val hasSite = false
    @Composable internal open fun ObserveSite() {}
    @Composable internal open fun SiteContent() {}
    @Composable internal open fun DeviceContent(openNetwork: () -> Unit) {
        ClientPage { InvitationCard(model) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            NetGoTheme {
                ObserveSite()
                ClientScreen(model, this@ViewerActivity, hasSite, { open -> DeviceContent(open) }) { SiteContent() }
            }
        }
    }
    override var documentPickerActive: Boolean
        get() = model.documentPickerActive
        set(value) { model.documentPickerActive = value }
    override fun openDocument(launch: () -> Unit) {
        documentPickerActive = true
        NativeRemote.releaseCurrentInput()
        try { launch() } catch (e: Exception) { documentPickerActive = false; throw e }
    }
    override fun onStop() {
        NativeRemote.releaseCurrentInput()
        if (!isChangingConfigurations && !documentPickerActive) model.closeRemote()
        super.onStop()
    }
}
