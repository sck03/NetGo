package org.netgo.client

import android.view.Surface
import androidx.annotation.Keep
import org.json.JSONObject
import org.json.JSONArray
import org.netgo.runtime.mobile.Client
import org.netgo.runtime.mobile.RemoteActivity
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.atomic.AtomicBoolean

@Keep
class NativeRemote(private val site: String, private val host: String, private val surface: Surface, private val controlClient: Client?, private val requestedCapabilities: Int, private val direct: Boolean) : RemoteActivity {
    @Volatile private var active = true
    private val closed = AtomicBoolean(false)
	val isActive: Boolean get() = active
	@Keep override fun controlActive(): Boolean = active
	@Volatile var presenting = true
    var capabilitiesChanged: ((Int) -> Unit)? = null
    var videoSizeChanged: ((Float) -> Unit)? = null
    @Volatile var videoAspectRatio = 16f / 9f; private set
    @Volatile var capabilities = 0; private set
    private var decoder: RemoteVideo? = null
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
        if (!accepted) NetGoRuntime.message.value = "操作尚未提交，连接不可用或任务队列已满"
        return accepted
    }
    @Keep fun onEvent(bytes: ByteArray) {
        runCatching {
            val value = JSONObject(bytes.toString(Charsets.UTF_8))
            val completion = value.optBoolean("done") && value.optString("action") in listOf("upload", "download")
            main.post { if (active || completion) event?.invoke(value) }
        }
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
    private fun sendInput(value: String): Boolean = active && capabilities and 2 != 0 && handle != 0L && inputNative(handle, value.toByteArray(Charsets.UTF_8))
    fun send(value: JSONObject): Boolean = sendInput(value.toString())
    fun key(vararg codes: Int): Boolean {
        val batch = JSONArray()
        fun event(code: Int, down: Boolean) = JSONObject().put("type", "key").put("code", code).put("down", down).put("extended", code in 33..40 || code == 45 || code == 46 || code == 91 || code == 92)
        for (code in codes) batch.put(event(code, true))
        for (code in codes.reversed()) batch.put(event(code, false))
        return sendInput(batch.toString())
    }
    fun click(button: Int): Boolean = sendInput(JSONArray().put(JSONObject().put("type", "button").put("button", button).put("down", true)).put(JSONObject().put("type", "button").put("button", button).put("down", false)).toString())
    fun wheel(delta: Int, horizontal: Boolean = false): Boolean = send(JSONObject().put("type", "wheel").put("delta", delta.coerceIn(-1200, 1200)).put("horizontal", horizontal))
    fun stop() { active = false; if (handle != 0L) cancelNative(handle); current.compareAndSet(this, null) }
    // The native core owns retry policy. Preserve terminal authorization errors
    // instead of letting JNI clear them into an indistinguishable transport error.
    @Keep fun control(method: String, path: String, body: String, key: String): ByteArray = try {
        (if (method == "CONTEXT") checkNotNull(controlClient).remoteContext(site) else checkNotNull(controlClient).remoteCall(site, method, path, body, key, this)).toByteArray(Charsets.UTF_8)
    } catch (error: Exception) {
        JSONObject().put("error", error.message ?: "remote_invalid_control_response").toString().toByteArray(Charsets.UTF_8)
    }
    @Keep fun sign(message: ByteArray): ByteArray = checkNotNull(controlClient).signPossession(site, message)
    @Keep fun onFormat(width: Int, height: Int, fps: Int, caps: Int): Boolean = try {
        if (!active || width !in 2..4096 || height !in 2..2160) false else {
            releaseMedia()
            audioUnavailable = false
            decoder = RemoteVideo(surface, width, height, fps, { active && presenting }, { onStatus("remote_decoder_failed"); stop() })
            if (caps and 4 != 0) sound = RemoteAudio { audioUnavailable = true; if (active) NetGoRuntime.message.value = "音频设备不可用，继续显示画面" }
            videoAspectRatio = width.toFloat() / height
            capabilities = caps
            main.post { if (active) { videoSizeChanged?.invoke(videoAspectRatio); capabilitiesChanged?.invoke(caps) } }
            true
        }
    } catch (_: Exception) { releaseMedia(); false }
    @Keep fun onVideoReady(): Int = if (active) decoder?.readiness() ?: -1 else -1
    @Keep fun onVideo(bytes: ByteArray, stamp: Long): Int = try {
        if (active) decoder?.write(bytes, stamp) ?: -1 else -1
    } catch (_: Exception) { -1 }
    @Keep fun onAudio(bytes: ByteArray): Boolean = active && sound?.write(bytes) == true
    @Keep fun onStatus(code: String) {
        if (!active) return
        val message = remoteAccessMessage(code)
        when (code) {
            "remote_connected", "remote_waiting_consent", "remote_closed", "remote_disconnected" -> Unit
            else -> failure = if (message == code) remoteAccessMessage("remote_failed") else message
        }
        NetGoRuntime.message.value = message +
            if (code == "remote_connected" && audioUnavailable) "（声音不可用）" else ""
    }
    private fun releaseMedia() {
        val codec = decoder; decoder = null
        val audio = sound; sound = null
        runCatching { codec?.close() }
        runCatching { audio?.close() }
    }
    @Keep fun onClosed() {
        if (!closed.compareAndSet(false, true)) return
        active = false; capabilities = 0
        releaseMedia()
        surface.release()
        main.post {
            capabilitiesChanged?.invoke(0); finished?.invoke(failure)
        }
        current.compareAndSet(this, null)
    }
    companion object {
        init { System.loadLibrary("netgo-remote-jni") }
        external fun initializeIdentityNative(seed: ByteArray): Boolean
        external fun deviceCodeNative(): String
        external fun invitationAddressNative(invitation: String): String?
        external fun textLimitNative(): Int
        external fun fileNameValidNative(name: ByteArray): Boolean
        private val current = AtomicReference<NativeRemote?>(null)
        fun stopSiteSession() { current.get()?.takeUnless { it.direct }?.stop() }
        fun releaseCurrentInput() { current.get()?.send(JSONObject().put("type", "release")) }
    }
}
