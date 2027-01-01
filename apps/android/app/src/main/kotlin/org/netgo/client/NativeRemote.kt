package org.netgo.client

import android.graphics.SurfaceTexture
import android.view.Surface
import androidx.annotation.Keep
import org.json.JSONObject
import org.json.JSONArray
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.atomic.AtomicBoolean

@Keep
class NativeRemote internal constructor(private val site: String, private val host: String, private val surface: Surface, private val controlClient: SiteControl?, private val requestedCapabilities: Int) {
    private val direct get() = controlClient == null
    @Volatile private var active = true
    private val closed = AtomicBoolean(false)
	val isActive: Boolean get() = active
	@Volatile var presenting = true
        set(value) { field = value; if (value) decoder?.resumePresentation() }
    var capabilitiesChanged: ((Int) -> Unit)? = null
    var connecting: ((String) -> Unit)? = null
    var firstFrame: ((Long?) -> Unit)? = null
    private var display: Long? = null
    @Volatile var inputReady = false
    @Volatile var muted = false
    var audioFailed: (() -> Unit)? = null
    var videoSizeChanged: ((Float) -> Unit)? = null
    @Volatile var videoAspectRatio = 16f / 9f; private set
    @Volatile var capabilities = 0; private set
    @Volatile private var decoder: RemoteVideo? = null
    private var sound: RemoteAudio? = null
    @Volatile private var audioUnavailable = false
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    @Volatile private var handle = 0L
    var event: ((JSONObject)->Unit)? = null
    @Volatile private var failure: String? = null
    var finished: ((String?) -> Unit)? = null
    private external fun commandNative(handle:Long,json:ByteArray):Boolean
    fun command(value:JSONObject):Boolean {
        val accepted = active && capabilities != 0 && handle != 0L && commandNative(handle,value.toString().toByteArray(Charsets.UTF_8))
        if (!accepted) viewerMessage.value = "操作尚未提交，连接不可用或任务队列已满"
        return accepted
    }
    @Keep fun onEvent(bytes: ByteArray) {
        try {
            val value = JSONObject(bytes.toString(Charsets.UTF_8))
            if (value.optString("action") == "session.display") {
                // Delivered synchronously before the corresponding decoder is opened.
                display = value.getLong("display")
                return
            }
            if (value.optString("action") == "session.permissions") {
                val narrowed = capabilities and value.getInt("capabilities")
                capabilities = narrowed
                if (narrowed and ClientContract.input == 0) inputReady = false
                if (narrowed and ClientContract.audio == 0) closeAudio()
                main.post { if (active) capabilitiesChanged?.invoke(capabilities) }
                return
            }
            val completion = value.optBoolean("done") && value.optString("action") in listOf("upload", "download")
            main.post { if (active || completion) event?.invoke(value) }
        } catch (_: org.json.JSONException) { onStatus("remote_invalid_message") }
    }
    private external fun startNative(site: String, host: String, capabilities: Int, direct: Boolean): Long
    private external fun cancelNative(handle: Long)
    private external fun inputNative(handle: Long, json: ByteArray): Boolean
    fun start() {
        handle = startNative(site, host, requestedCapabilities, direct)
        if (handle == 0L) { onStatus("remote_client_failed"); onClosed() }
        else {
            current.set(this)
            if (!active) { cancelNative(handle); current.compareAndSet(this, null) }
        }
    }
    private fun sendInput(value: String, release: Boolean = false): Boolean =
        active && (release || (presenting && inputReady)) && capabilities and ClientContract.input != 0 &&
            handle != 0L && inputNative(handle, value.toByteArray(Charsets.UTF_8))
    fun releaseInput(): Boolean = sendInput("""{"type":"release"}""", release = true)
    fun send(value: JSONObject): Boolean = sendInput(value.toString())
    fun send(batch: JSONArray): Boolean = sendInput(batch.toString())
    fun key(vararg codes: Int): Boolean {
        val batch = JSONArray()
        fun event(code: Int, down: Boolean) = JSONObject().put("type", "key").put("code", code).put("down", down).put("extended", remoteKeyExtended(code))
        for (code in codes) batch.put(event(code, true))
        for (code in codes.reversed()) batch.put(event(code, false))
        return sendInput(batch.toString())
    }
    fun wheel(delta: Int, horizontal: Boolean = false): Boolean = send(JSONObject().put("type", "wheel").put("delta", delta.coerceIn(-1200, 1200)).put("horizontal", horizontal))
    fun stop() { active = false; if (handle != 0L) cancelNative(handle); current.compareAndSet(this, null) }
    // The native core owns retry policy. Preserve terminal authorization errors
    // instead of letting JNI clear them into an indistinguishable transport error.
    @Keep fun control(method: String, path: String, body: ByteArray, key: String, cleanupMs: Int): ByteArray = try {
        val deadline = android.os.SystemClock.elapsedRealtime() + cleanupMs
        checkNotNull(controlClient).call(method, path, body.decodeToString(), key) {
            if (cleanupMs > 0) android.os.SystemClock.elapsedRealtime() < deadline else active
        }.toByteArray(Charsets.UTF_8)
    } catch (error: Exception) {
        JSONObject().put("error", error.message ?: "remote_invalid_control_response").toString().toByteArray(Charsets.UTF_8)
    }
    @Keep fun sign(message: ByteArray): ByteArray = checkNotNull(controlClient).sign(message)
    @Keep fun supportsAv1(): Boolean = RemoteVideo.supportsAv1
    @Keep fun onFormat(width: Int, height: Int, fps: Int, caps: Int, codec: Int): Boolean = try {
        if (!active || width !in 2..ClientContract.maxVideoSide || height !in 2..ClientContract.maxVideoSide ||
            width * height > ClientContract.maxVideoPixels || fps !in 1..ClientContract.maxVideoFps) false else {
            closeVideo()
            val source = display
            val video = RemoteVideo(surface, width, height, fps, codec, { active && presenting }) { rendered ->
                main.post { if (active && decoder === rendered) firstFrame?.invoke(source) }
            }
            decoder = video
            if (caps and ClientContract.audio == 0) closeAudio()
            videoAspectRatio = width.toFloat() / height
            capabilities = caps
            main.post {
                if (active && decoder === video) {
                    videoSizeChanged?.invoke(videoAspectRatio)
                    capabilitiesChanged?.invoke(capabilities)
                }
            }
            true
        }
    } catch (_: Exception) { closeVideo(); false }
    internal fun surfaceUpdated(texture: SurfaceTexture) {
        decoder?.surfaceUpdated(texture)
    }
    @Keep fun onVideoReady(): Int = if (active) decoder?.readiness() ?: -1 else -1
    @Keep fun onVideo(bytes: ByteArray, stamp: Long): Int = try {
        if (active) decoder?.write(bytes, stamp) ?: -1 else -1
    } catch (_: Exception) { -1 }
    fun retryAudio() {
        if (active && capabilities and ClientContract.audio != 0) audioUnavailable = false
    }
    @Keep fun onAudio(bytes: ByteArray): Boolean {
        if (!active) return false
        if (!presenting || muted || capabilities and ClientContract.audio == 0 || audioUnavailable) {
            closeAudio()
            return true
        }
        // All device I/O stays on the media worker. Format changes keep a working stream.
        val output = sound ?: RemoteAudio().also { sound = it }
        val valid = output.write(bytes)
        if (!output.available) {
            closeAudio()
            audioUnavailable = true
            main.post { if (active && capabilities and ClientContract.audio != 0) audioFailed?.invoke() }
        }
        return valid
    }
    @Keep fun onStatus(code: String) {
        if (!active) return
        val message = remoteAccessMessage(code)
        when (code) {
            "remote_connecting", "remote_authorizing", "remote_waiting_consent" ->
                main.post { if (active) connecting?.invoke(message) }
            "remote_connected", "remote_closed", "remote_disconnected" -> Unit
            else -> if (failure == null) failure = if (message == code) remoteAccessMessage("remote_failed") else message
        }
        viewerMessage.value = failure ?: (message +
            if (code == "remote_connected" && audioUnavailable) "（声音不可用）" else "")
    }
    private fun closeVideo() {
        val codec = decoder; decoder = null
        try { codec?.close() } catch (_: Exception) { /* Already stopped. */ }
    }
    private fun closeAudio() {
        val audio = sound; sound = null
        try { audio?.close() } catch (_: Exception) { /* Already stopped. */ }
    }
    @Keep fun onClosed() {
        if (!closed.compareAndSet(false, true)) return
        active = false; capabilities = 0
        closeVideo()
        closeAudio()
        surface.release()
        main.post {
            capabilitiesChanged?.invoke(0); finished?.invoke(failure)
        }
        current.compareAndSet(this, null)
    }
    @Keep companion object {
        init { System.loadLibrary("netgo_sdk") }
        external fun initializeIdentityNative(seed: ByteArray): Boolean
        external fun deviceCodeNative(): String
        external fun invitationAddressNative(invitation: String): String?
        external fun textLimitNative(): Int
        external fun fileNameValidNative(name: ByteArray): Boolean
        private val current = AtomicReference<NativeRemote?>(null)
        fun stopSiteSession() { current.get()?.takeUnless { it.direct }?.stop() }
    }
}
