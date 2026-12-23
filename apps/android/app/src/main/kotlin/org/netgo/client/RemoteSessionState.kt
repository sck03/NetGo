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
import kotlinx.coroutines.launch
import kotlinx.coroutines.CancellationException
import org.json.JSONObject
import java.io.File

// Owns the native session, surface and in-progress transfer reservations. Finished
// downloads belong to the application store, independently of the viewer.
internal class RemoteSessionState(
    val context: Context, val site: String, val host: String,
    private val viewOnly: Boolean, private val audio: Boolean, val direct: Boolean = false
) : AutoCloseable {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val downloads = RemoteDownloads.shared(context)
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
    var pendingTransfer by mutableStateOf<JSONObject?>(null)
    var uploadPath by mutableStateOf<File?>(null)
    var uploadOwner: NativeRemote? = null
    var importing by mutableStateOf(false)
    var downloadPending by mutableStateOf(false)
    private var downloadPath: File? = null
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
            val client = if (direct) null else (NetGoRuntime.client ?: return output)
            started = true
            val session = NativeRemote(site, host, Surface(output), client,
                NativeRemote.viewerCapabilitiesNative(viewOnly, audio), direct)
            remote = session
            session.videoSizeChanged = { videoRatio = it }
            session.capabilitiesChanged = { capabilities = it; if (it and 2 == 0) textInput.interrupt() }
            session.event = ::receive
            session.finished = {
                finished = true
                downloadPath?.let { downloads.finish(it, false) }; downloadPath = null
                if (uploadOwner === session) {
                    uploadPath?.delete(); uploadPath = null; uploadOwner = null
                }
                downloadPending = false
                capabilities = 0
                videoStats = ""
                textInput.interrupt()
                releaseTextureIfUnused()
            }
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
        if (value.optBoolean("done") && value.optString("action") == "download") {
            downloadPath?.takeIf { it.absolutePath == value.optString("path") }?.let {
                downloads.finish(it, !value.has("error"))
                downloadPath = null
                downloadPending = false
            }
        }
        if (closed) return
        if (value.optString("action") == "video.stats") { videoStats = value.optString("summary"); return }
        if (value.optString("action") == "input") { textInput.receive(value); return }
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
            }
        }
    }

    fun download(name: String) {
        if (closed || downloadPending) return
        downloadPending = true
        scope.launch {
            try {
                downloads.prepare(name) { file ->
                    if (!closed && remote?.command(JSONObject().put("action", "download")
                            .put("name", name).put("path", file.absolutePath)) == true) {
                        downloadPath = file
                        true
                    } else false
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (error: Exception) { NetGoRuntime.message.value = error.message ?: "无法准备下载文件" }
            finally { downloadPending = downloadPath != null }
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
        textInput.interrupt()
        if (uploadOwner == null) { uploadPath?.delete(); uploadPath = null }
        remote?.stop()
        // Otherwise onClosed releases the texture after the native worker drains.
        releaseTextureIfUnused()
    }
}
