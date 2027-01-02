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
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject
import java.lang.ref.WeakReference

internal enum class RemotePhase { CONNECTING, CONNECTED, ENDED, FAILED }

// Owns the native session, surface and in-progress transfer reservations. Finished
// downloads belong to the application store, independently of the viewer.
internal class RemoteSessionState(
    val context: Context, val site: String, val host: String,
    val requested: Int, private val control: SiteControl? = null, platform: String = "",
    private var password: ByteArray = byteArrayOf()
) : AutoCloseable {
    val usedPassword = password.isNotEmpty()
    fun retryDraft() = DirectRequest(host, retryPermissions, keyboardPlatform)
    val direct get() = control == null
    private var retryPermissions = requested
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val viewerMessage = MutableStateFlow("")
    val textInput = RemoteTextInput(scope, viewerMessage)
    var keyboardPlatform by mutableStateOf(RemotePlatform.fromName(platform))
    var remote by mutableStateOf<NativeRemote?>(null)
        private set
    val inputPreferences = RemoteInputPreferences(context)
    var rightClickPending by mutableStateOf(false)
    var muted by mutableStateOf(false)
        private set
    var audioUnavailable by mutableStateOf(false)
        private set
    var hasFrame by mutableStateOf(false)
        private set
    var inputConfirmed by mutableStateOf(false)
        private set
    var inputFailure by mutableStateOf("")
        private set
    private var targetDisplay by mutableStateOf<Long?>(null)
    val switching get() = targetDisplay != null
    val inputReady get() = hasFrame && !switching && capabilities and ClientContract.input != 0 && !finished
    private fun cancelGesture() {
        currentOwner?.cancelGesture()
        rightClickPending = false
    }
    fun releaseInput(): Boolean {
        cancelGesture()
        return remote?.releaseInput() == true
    }
    fun clickAtPointer(button: Int) {
        if (currentOwner?.clickFromTools(button) != true) {
            viewerMessage.value = "点击未发送，请先在画面上移动指针或轻点定位"
        }
    }
    fun scrollAtPointer(delta: Int) {
        if (currentOwner?.scrollFromTools(delta) != true) {
            viewerMessage.value = "滚动未发送，请先在画面上移动指针或轻点定位"
        }
    }
    fun toggleSound() {
        if (capabilities and ClientContract.audio == 0) return
        if (audioUnavailable) {
            audioUnavailable = false
            muted = false
            remote?.retryAudio()
            viewerMessage.value = "正在重试本机音频输出"
        } else muted = !muted
        remote?.muted = muted
    }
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
    // The session can outlive an Activity. Never retain its view across rotation.
    private var presentationOwner: WeakReference<RemoteInput>? = null
    private val currentOwner get() = presentationOwner?.get()
    fun ownsInput(owner: RemoteInput) = currentOwner === owner
    private var foreground = true
    private var started = false
    var phase by mutableStateOf(RemotePhase.CONNECTING)
        private set
    var connectionMessage by mutableStateOf(remoteAccessMessage("remote_connecting"))
        private set
    val finished get() = phase == RemotePhase.ENDED || phase == RemotePhase.FAILED
    var endReason by mutableStateOf("")
        private set
    private var closed = false
    private var stoppedReason: String? = null
    val transfers = RemoteTransfers(context, scope, viewerMessage) { action, file, name ->
        !closed && remote?.command(JSONObject().put("action", action)
            .put("name", name).put("path", file.absolutePath)) == true
    }

    fun attach(owner: RemoteInput, available: SurfaceTexture): SurfaceTexture {
        if (presentationOwner != null && !ownsInput(owner)) releaseInput()
        presentationOwner = WeakReference(owner)
        val output = texture ?: available.also { texture = it }
        if (!started && !closed && !finished) {
            started = true
            val session = NativeRemote(site, host, Surface(output), control, requested, viewerMessage)
            remote = session
            session.connecting = { if (remote === session && !finished) connectionMessage = it }
            session.videoSizeChanged = { videoRatio = it }
            session.firstFrame = { source ->
                if (targetDisplay == null || targetDisplay == source) {
                    targetDisplay = null
                    hasFrame = true
                    session.inputReady = inputReady
                }
            }
            session.audioFailed = {
                audioUnavailable = true
                viewerMessage.value = "音频设备不可用，继续显示画面"
            }
            session.capabilitiesChanged = {
                if (it and ClientContract.view != 0) retryPermissions = retryPermissions and it
                if (it != 0) phase = RemotePhase.CONNECTED
                val lostInput = capabilities and ClientContract.input != 0 && it and ClientContract.view != 0
                capabilities = it
                transfers.permissions(it)
                if (it and ClientContract.download == 0) { files = emptyList(); nextAfter = ""; listing = false }
                if (it and ClientContract.input == 0) {
                    inputConfirmed = false
                    inputFailure = ""
                    if (lostInput) viewerMessage.value = remoteAccessMessage("remote_input_revoked")
                    currentOwner?.invalidatePointer()
                    rightClickPending = false
                    textInput.interrupt()
                }
                if (it and ClientContract.view == 0) {
                    picture = null; picturePending = false; hasFrame = false; targetDisplay = null
                }
                session.inputReady = inputReady
            }
            session.event = ::receive
            session.finished = ::finish
            try { session.start(password) } finally {
                password.fill(0)
                password = byteArrayOf()
            }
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

    fun detach(owner: RemoteInput) {
        if (!ownsInput(owner)) return
        owner.invalidatePointer()
        presentationOwner = null
        remote?.presenting = false
        releaseTextureIfUnused()
    }

    fun setForeground(value: Boolean) {
        foreground = value
        if (!value) {
            currentOwner?.invalidatePointer()
            rightClickPending = false
            textInput.interrupt()
        }
        remote?.presenting = value && currentOwner != null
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

    fun reconnect() = RemoteSessionState(context, site, host, retryPermissions, control, keyboardPlatform.name)

    private fun receive(value: JSONObject) {
        if (value.optBoolean("done") && value.has("path")) {
            transfers.complete(value.optString("action"), value.optString("path"), !value.has("error"))
        }
        if (value.has("transfer_id")) { queue.receive(value); return }
        if (closed || finished) return
        if (value.optString("action") == "file.list") listing = false
        if (value.optString("action") == "video.stats") {
            val recoveries = value.optLong("recoveries", 0)
            videoStats = value.optString("summary") + if (recoveries > 0) " · 解码恢复 $recoveries 次" else ""
            return
        }
        if (value.optString("action") == "session.input") {
            if (capabilities and ClientContract.input == 0) return
            val feedback = value.optJSONObject("feedback") ?: return
            val failures = feedback.optJSONObject("failures") ?: return
            inputConfirmed = feedback.optBoolean("confirmed")
            inputFailure = failures.keys().asSequence().sorted().joinToString(" · ") { key ->
                remoteAccessMessage("input_kind_$key") + " " + remoteAccessMessage(failures.optString(key))
            }
            return
        }
        if (value.optString("action") == "input") {
            if (value.optString("type") == "text" && value.has("id")) textInput.receive(value)
            return
        }
        if (value.optString("action") == "session.configure" && value.has("error")) {
            picturePending = false
            targetDisplay = null
            remote?.inputReady = inputReady
        }
        if (value.optString("action") == "session.settings" && !value.has("error")) {
            picture = RemotePicture.parse(value)
            picturePending = false
            return
        }
        when {
            value.has("error") -> viewerMessage.value = remoteAccessMessage(value.optString("error"))
            value.optString("action") == "clipboard.set" -> viewerMessage.value = "剪贴板已发送"
            value.optString("action") == "clipboard.get" && capabilities and ClientContract.clipboard != 0 -> {
                val text = value.optString("text")
                viewerMessage.value = if (text.isEmpty()) "远端剪贴板没有文字"
                else runCatching {
                    context.getSystemService(ClipboardManager::class.java)
                        .setPrimaryClip(ClipData.newPlainText("NetGo", text))
                    "已复制远端剪贴板"
                }.getOrDefault("无法写入本机剪贴板")
            }
            value.has("files") && capabilities and ClientContract.download != 0 -> {
                val list = value.getJSONArray("files")
                files = (0 until list.length()).map { list.getJSONObject(it).getString("name") }
                nextAfter = value.optString("next_after")
            }
        }
    }

    fun sendClipboard() {
        if (capabilities and ClientContract.clipboard == 0) return
        val text = try {
            context.getSystemService(ClipboardManager::class.java).primaryClip
                ?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
        } catch (_: SecurityException) {
            viewerMessage.value = "无法读取本机剪贴板"
            return
        }
        when {
            text.isNullOrEmpty() -> viewerMessage.value = "本机剪贴板没有文字"
            '\u0000' in text -> viewerMessage.value = remoteAccessMessage("remote_clipboard_invalid")
            text.toByteArray().size > NativeRemote.textLimitNative() ->
                viewerMessage.value = remoteAccessMessage("remote_clipboard_too_large")
            else -> remote?.command(JSONObject().put("action", "clipboard.set").put("text", text))
        }
    }

    fun listFiles(after: String = "") {
        if (listing || capabilities and ClientContract.download == 0) return
        listing = remote?.command(JSONObject().put("action", "file.list").put("after", after)) == true
        if (listing) { files = emptyList(); nextAfter = "" }
    }

    fun configurePicture(quality: Int? = null, display: Long? = null) {
        val current = picture ?: return
        if (picturePending || switching || capabilities and ClientContract.view == 0 ||
            (display != null && (!inputReady || !current.canSwitchDisplay || display == current.display))) return
        if (display != null) {
            currentOwner?.invalidatePointer()
            targetDisplay = display
            remote?.inputReady = false
        }
        val request = JSONObject().put("action", "session.configure")
        quality?.let { request.put("quality", it) }
        display?.let { request.put("display", it) }
        picturePending = remote?.command(request) == true
        if (!picturePending) {
            targetDisplay = null
            remote?.inputReady = inputReady
            viewerMessage.value = "画面设置尚未发送，请重试"
        }
    }

    fun cancelTransfer(id: Long? = null) {
        if (id == null) transfers.cancelPreparation()
        val request = JSONObject().put("action", "cancel")
        if (id != null) request.put("transfer_id", id)
        remote?.command(request)
    }

    private fun releaseTextureIfUnused() {
        if ((finished || closed) && remote == null && currentOwner == null) {
            texture?.release()
            texture = null
        }
    }

    override fun close() {
        if (closed) return
        password.fill(0)
        closed = true
        releaseInput()
        transfers.permissions(0)
        scope.cancel()
        textInput.interrupt()
        remote?.stop()
        // Otherwise onClosed releases the texture after the native worker drains.
        releaseTextureIfUnused()
    }
}
