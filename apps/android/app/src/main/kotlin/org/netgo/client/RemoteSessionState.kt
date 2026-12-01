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
import java.io.File

// One owner for the native session, decoder surface and transfer files. Views
// attach/detach presentation; they cannot destroy a session during recreation.
internal class RemoteSessionState(
    val context: Context, val site: String, val host: String,
    private val viewOnly: Boolean, private val audio: Boolean
) : AutoCloseable {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val downloads = RemoteDownloads(context.cacheDir)
    var remote by mutableStateOf<NativeRemote?>(null)
        private set
    var videoRatio by mutableFloatStateOf(16f / 9f)
        private set
    var capabilities by mutableStateOf(0)
        private set
    var files by mutableStateOf<List<String>>(emptyList())
        private set
    var pendingTransfer by mutableStateOf<JSONObject?>(null)
    var uploadPath by mutableStateOf<File?>(null)
    var uploadOwner: NativeRemote? = null
    var importing by mutableStateOf(false)
    var downloaded by mutableStateOf<File?>(null)
    var downloadPending by mutableStateOf(false)
    var exporting by mutableStateOf(false)
    var texture: SurfaceTexture? = null
        private set
    private var presentationOwner: Any? = null
    private var started = false
    private var finished = false
    private var closed = false

    fun attach(owner: Any, available: SurfaceTexture): SurfaceTexture {
        presentationOwner = owner
        val output = texture ?: available.also { texture = it }
        if (!started && !closed) {
            val client = NetGoRuntime.client ?: return output
            started = true
            val session = NativeRemote(site, host, Surface(output), client,
                1 or 8 or 16 or 32 or (if (viewOnly) 0 else 2) or (if (audio) 4 else 0))
            remote = session
            session.videoSizeChanged = { videoRatio = it }
            session.capabilitiesChanged = { capabilities = it }
            session.event = ::receive
            session.finished = {
                finished = true
                downloads.finish()
                if (uploadOwner === session) {
                    uploadPath?.delete(); uploadPath = null; uploadOwner = null
                }
                downloadPending = false
                capabilities = 0
                releaseTextureIfUnused()
            }
            downloads.started()
            session.start()
        }
        remote?.presenting = true
        return output
    }

    fun detach(owner: Any) {
        if (presentationOwner !== owner) return
        presentationOwner = null
        remote?.presenting = false
        releaseTextureIfUnused()
    }

    private fun receive(value: JSONObject) {
        if (closed) return
        when {
            value.has("error") -> NetGoRuntime.message.value = "操作失败：" + value.optString("error")
            value.optString("action") == "clipboard.get" -> {
                context.getSystemService(ClipboardManager::class.java)
                    .setPrimaryClip(ClipData.newPlainText("NetGo", value.optString("text")))
                NetGoRuntime.message.value = "已复制远端剪贴板"
            }
            value.has("files") -> {
                val list = value.getJSONArray("files")
                files = (0 until list.length()).map { list.getJSONObject(it).getString("name") }
            }
            value.has("bytes") -> NetGoRuntime.message.value =
                "传输：${value.optLong("bytes")} / ${value.optLong("size")} 字节"
        }
        if (value.optBoolean("done")) {
            when (value.optString("action")) {
                "upload" -> { uploadPath?.delete(); uploadPath = null; uploadOwner = null }
                "download" -> {
                    downloadPending = false
                    if (!value.has("error")) downloaded = File(value.getString("path"))
                }
            }
        }
    }

    private fun releaseTextureIfUnused() {
        if (closed && (!started || finished) && presentationOwner == null) {
            texture?.release()
            texture = null
        }
    }

    override fun close() {
        if (closed) return
        closed = true
        pendingTransfer = null
        scope.cancel()
        downloads.dispose()
        if (uploadOwner == null) { uploadPath?.delete(); uploadPath = null }
        remote?.stop()
        // Otherwise onClosed releases the texture after the native worker drains.
        releaseTextureIfUnused()
    }
}
