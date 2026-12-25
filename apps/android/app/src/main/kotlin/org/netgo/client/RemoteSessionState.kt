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
    private val requested: Int, val direct: Boolean = false
) : AutoCloseable {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val textInput = RemoteTextInput(scope)
    var remote by mutableStateOf<NativeRemote?>(null)
        private set
    var videoRatio by mutableFloatStateOf(16f / 9f)
        private set
    var videoStats by mutableStateOf("")
        private set
    var capabilities by mutableStateOf(0)
        private set
    var files by mutableStateOf<List<String>>(emptyList())
        private set
    var texture: SurfaceTexture? = null
        private set
    private var presentationOwner: Any? = null
    private var started = false
    var phase by mutableStateOf(RemotePhase.CONNECTING)
        private set
    val finished get() = phase == RemotePhase.ENDED || phase == RemotePhase.FAILED
    var endReason by mutableStateOf("")
        private set
    private var closed = false
    val transfers = RemoteTransfers(context, scope) { action, file, name ->
        !closed && remote?.command(JSONObject().put("action", action)
            .put("name", name).put("path", file.absolutePath)) == true
    }

    fun attach(owner: Any, available: SurfaceTexture): SurfaceTexture {
        presentationOwner = owner
        val output = texture ?: available.also { texture = it }
        if (!started && !closed && !finished) {
            val client = if (direct) null else NetGoRuntime.client
            if (!direct && client == null) {
                finish("站点连接已断开，请重新连接站点。")
                return output
            }
            started = true
            val session = NativeRemote(site, host, Surface(output), client, requested, direct)
            remote = session
            session.videoSizeChanged = { videoRatio = it }
            session.capabilitiesChanged = {
                if (it != 0) phase = RemotePhase.CONNECTED
                capabilities = it
                transfers.permissions(it)
                if (it and 32 == 0) files = emptyList()
                if (it and 2 == 0) textInput.interrupt()
            }
            session.event = ::receive
            session.finished = ::finish
            session.start()
        }
        remote?.presenting = true
        return output
    }

    private fun finish(failure: String?) {
        phase = if (failure == null) RemotePhase.ENDED else RemotePhase.FAILED
        endReason = failure ?: "可以返回主机列表或使用邀请重新连接。"
        remote = null
        transfers.drained()
        videoStats = ""
        releaseTextureIfUnused()
    }

    fun detach(owner: Any) {
        if (presentationOwner !== owner) return
        presentationOwner = null
        remote?.presenting = false
        releaseTextureIfUnused()
    }

    private fun receive(value: JSONObject) {
        if (value.optBoolean("done") && value.has("path")) {
            transfers.complete(value.optString("action"), value.optString("path"), !value.has("error"))
        }
        if (closed || finished) return
        if (value.optString("action") == "video.stats") { videoStats = value.optString("summary"); return }
        if (value.optString("action") == "input") { textInput.receive(value); return }
        when {
            value.has("error") -> NetGoRuntime.message.value = "操作失败：" + value.optString("error")
            value.optString("action") == "clipboard.get" && capabilities and 8 != 0 -> {
                context.getSystemService(ClipboardManager::class.java)
                    .setPrimaryClip(ClipData.newPlainText("NetGo", value.optString("text")))
                NetGoRuntime.message.value = "已复制远端剪贴板"
            }
            value.has("files") && capabilities and 32 != 0 -> {
                val list = value.getJSONArray("files")
                files = (0 until list.length()).map { list.getJSONObject(it).getString("name") }
            }
            value.has("bytes") -> NetGoRuntime.message.value =
                "传输：${value.optLong("bytes")} / ${value.optLong("size")} 字节"
        }
    }

    fun cancelTransfer() {
        transfers.cancelPreparation()
        remote?.command(JSONObject().put("action", "cancel"))
    }

    private fun releaseTextureIfUnused() {
        if ((finished || (closed && !started)) && presentationOwner == null) {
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
