package org.netgo.client

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.SurfaceTexture
import android.view.Surface
import androidx.compose.runtime.*
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.json.JSONObject

internal enum class RemotePhase { CONNECTING, CONNECTED, ENDED, FAILED }

// Owns the native session, surface and in-progress transfer reservations. Finished
// downloads belong to the application store, independently of the viewer.
internal class RemoteSessionState(
    val context: Context, val site: String, val host: String,
    private val requested: Int, private val control: SiteControl? = null, platform: String = ""
) : AutoCloseable {
    val direct get() = control == null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val textInput = RemoteTextInput(scope)
    var keyboardPlatform by mutableStateOf(RemotePlatform.fromName(platform))
    var remote by mutableStateOf<NativeRemote?>(null)
        private set
    val inputPreferences = RemoteInputPreferences(context)
    var trackpad: Boolean
        get() = inputPreferences.trackpad
        set(value) { inputPreferences.trackpad = value; inputPreferences.save() }
    var videoRatio by mutableFloatStateOf(16f / 9f)
        private set
    var videoStats by mutableStateOf("")
        private set
    var picture by mutableStateOf<RemotePicture?>(null)
        private set
    var picturePending by mutableStateOf(false)
        private set
    var capabilities by mutableStateOf(0)
        private set
    val queue = TransferQueue()
    var nextAfter by mutableStateOf("")
        private set
    var listing by mutableStateOf(false)
        private set
    var files by mutableStateOf<List<String>>(emptyList())
        private set
    var texture: SurfaceTexture? = null
        private set
    private var presentationOwner: Any? = null
    private var foreground = true
    private var started = false
    var phase by mutableStateOf(RemotePhase.CONNECTING)
        private set
    val finished get() = phase == RemotePhase.ENDED || phase == RemotePhase.FAILED
    var endReason by mutableStateOf("")
        private set
    private var closed = false
    private var stoppedReason: String? = null
    val transfers = RemoteTransfers(context, scope) { action, file, name ->
        !closed && remote?.command(JSONObject().put("action", action)
            .put("name", name).put("path", file.absolutePath)) == true
    }

    fun attach(owner: Any, available: SurfaceTexture): SurfaceTexture {
        presentationOwner = owner
        val output = texture ?: available.also { texture = it }
        if (!started && !closed && !finished) {
            started = true
            val session = NativeRemote(site, host, Surface(output), control, requested)
            remote = session
            session.videoSizeChanged = { videoRatio = it }
            session.capabilitiesChanged = {
                if (it != 0) phase = RemotePhase.CONNECTED
                capabilities = it
                transfers.permissions(it)
                if (it and ClientContract.download == 0) { files = emptyList(); nextAfter = ""; listing = false }
                if (it and ClientContract.input == 0) textInput.interrupt()
                if (it and ClientContract.view == 0) { picture = null; picturePending = false }
            }
            session.event = ::receive
            session.finished = ::finish
            session.start()
        }
        remote?.presenting = foreground
        return output
    }

    private fun finish(failure: String?) {
        phase = if (failure == null || stoppedReason != null) RemotePhase.ENDED else RemotePhase.FAILED
        endReason = stoppedReason ?: failure ?: "可以重新连接，或返回设备列表。"
        textInput.interrupt()
        remote = null
        transfers.drained()
        queue.drain()
        videoStats = ""
        picture = null
        picturePending = false
        releaseTextureIfUnused()
    }

    fun detach(owner: Any) {
        if (presentationOwner !== owner) return
        presentationOwner = null
        remote?.presenting = false
        releaseTextureIfUnused()
    }

    fun setForeground(value: Boolean) {
        foreground = value
        if (!value) {
            NativeRemote.releaseCurrentInput()
            textInput.interrupt()
        }
        remote?.presenting = value && presentationOwner != null
    }

    // Keep the reason and connection target in memory for an explicit retry.
    // A retry establishes a new session and obtains fresh remote authorization.
    fun stopForBackground(reason: String = "应用已进入后台或锁屏，已停止远控以保护隐私并释放资源。返回前台后可重新连接。") {
        if (finished) return
        stoppedReason = reason
        phase = RemotePhase.ENDED
        endReason = reason
        close()
    }

    fun reconnect() = RemoteSessionState(context, site, host, requested, control, keyboardPlatform.name)

    private fun receive(value: JSONObject) {
        if (value.optBoolean("done") && value.has("path")) {
            transfers.complete(value.optString("action"), value.optString("path"), !value.has("error"))
        }
        if (value.has("transfer_id")) { queue.receive(value); return }
        if (closed || finished) return
        if (value.optString("action") == "file.list") listing = false
        if (value.optString("action") == "video.stats") { videoStats = value.optString("summary"); return }
        if (value.optString("action") == "input") { textInput.receive(value); return }
        if (value.optString("action") == "session.configure" && value.has("error")) picturePending = false
        if (value.optString("action") == "session.settings" && !value.has("error")) {
            picture = RemotePicture.parse(value)
            picturePending = false
            return
        }
        when {
            value.has("error") -> viewerMessage.value = remoteAccessMessage(value.optString("error"))
            value.optString("action") == "clipboard.get" && capabilities and ClientContract.clipboard != 0 -> {
                context.getSystemService(ClipboardManager::class.java)
                    .setPrimaryClip(ClipData.newPlainText("NetGo", value.optString("text")))
                viewerMessage.value = "已复制远端剪贴板"
            }
            value.has("files") && capabilities and ClientContract.download != 0 -> {
                val list = value.getJSONArray("files")
                files = (0 until list.length()).map { list.getJSONObject(it).getString("name") }
                nextAfter = value.optString("next_after")
            }
        }
    }

    fun listFiles(after: String = "") {
        if (listing || capabilities and ClientContract.download == 0) return
        listing = remote?.command(JSONObject().put("action", "file.list").put("after", after)) == true
        if (listing) { files = emptyList(); nextAfter = "" }
    }

    fun configurePicture(quality: Int? = null, display: Long? = null) {
        val current = picture ?: return
        if (picturePending || capabilities and ClientContract.view == 0 ||
            (display != null && !current.canSwitchDisplay)) return
        NativeRemote.releaseCurrentInput()
        val request = JSONObject().put("action", "session.configure")
        quality?.let { request.put("quality", it) }
        display?.let { request.put("display", it) }
        picturePending = remote?.command(request) == true
        if (!picturePending) viewerMessage.value = "画面设置尚未发送，请重试"
    }

    fun cancelTransfer(id: Long? = null) {
        if (id == null) transfers.cancelPreparation()
        remote?.command(JSONObject().put("action", "cancel").put("transfer_id", id))
    }

    private fun releaseTextureIfUnused() {
        if ((finished || closed) && remote == null && presentationOwner == null) {
            texture?.release()
            texture = null
        }
    }

    override fun close() {
        if (closed) return
        closed = true
        transfers.permissions(0)
        scope.cancel()
        textInput.interrupt()
        remote?.stop()
        // Otherwise onClosed releases the texture after the native worker drains.
        releaseTextureIfUnused()
    }
}
