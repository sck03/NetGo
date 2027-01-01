package org.netgo.client

import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import java.util.ArrayDeque
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

// Codec callbacks drain decoded frames independently of incoming packets. A
// static desktop's last frame is therefore presented without another packet.
internal class RemoteVideo(
    surface: Surface, width: Int, height: Int, fps: Int, codecId: Int,
    private val presenting: () -> Boolean, firstFrame: (RemoteVideo) -> Unit
) : AutoCloseable {
    companion object {
        private val decoders by lazy { MediaCodecList(MediaCodecList.REGULAR_CODECS) }
        // The current handshake carries one AV1 flag, not a size/rate range.
        // A phone can handle a smaller stream without supporting 1080p60.
        // Always probe the negotiated format again before decoder allocation.
        val supportsAv1 by lazy {
            runCatching {
                listOf(Triple(1920, 1080, 60), Triple(1920, 1080, 30), Triple(1280, 720, 30))
                    .any { (width, height, fps) ->
                        hardwareDecoder(av1Format(width, height, fps), width, height, fps) != null
                    }
            }.getOrDefault(false)
        }

        private fun av1Format(width: Int, height: Int, fps: Int) =
            MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AV1, width, height).apply {
                setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            }

        private fun hardwareDecoder(format: MediaFormat, width: Int, height: Int, fps: Int): MediaCodecInfo? =
            decoders.codecInfos.firstOrNull { info ->
                !info.isEncoder && info.isHardwareAccelerated && !info.isAlias && runCatching {
                    val capabilities = info.getCapabilitiesForType(format.getString(MediaFormat.KEY_MIME)!!)
                    capabilities.isFormatSupported(format) &&
                        capabilities.videoCapabilities?.areSizeAndRateSupported(width, height, fps.toDouble()) == true
                }.getOrDefault(false)
            }
    }

    private data class Packet(val bytes: ByteArray, val stamp: Long)
    private val lock = ReentrantLock()
    private val packets = ArrayDeque<Packet>()
    private val inputs = ArrayDeque<Int>()
    private val thread = HandlerThread("NetGoVideo").apply { start() }
    private val handler = Handler(thread.looper)
    @Volatile private var closed = false
    @Volatile private var broken = false
    private var codec: MediaCodec? = null
    // Keep one output owned by MediaCodec while detached. New output replaces
    // it; reattachment presents the final static frame without another packet.
    private var retainedOutput: Int? = null
    private var onFirstFrame: ((RemoteVideo) -> Unit)? = firstFrame
    @Volatile private var firstOutputUs: Long? = null

    init {
        try {
            val mime = when (codecId) {
                ClientContract.codecH264 -> MediaFormat.MIMETYPE_VIDEO_AVC
                ClientContract.codecAv1 -> MediaFormat.MIMETYPE_VIDEO_AV1
                else -> error("remote_invalid_format")
            }
            val format = MediaFormat.createVideoFormat(mime, width, height).apply {
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, ClientContract.maxPictureBytes)
                setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            }
            val name = hardwareDecoder(format, width, height, fps)?.name
                ?: (if (codecId == ClientContract.codecH264) decoders.findDecoderForFormat(format) else null)
                ?: error("remote_decoder_unavailable")
            val decoder = MediaCodec.createByCodecName(name)
            codec = decoder
            decoder.setCallback(object : MediaCodec.Callback() {
                override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                    if (closed || broken) return
                    lock.withLock { inputs.addLast(index) }
                    pump()
                }
                override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                    if (closed || broken) return
                    try {
                        if (onFirstFrame != null && firstOutputUs == null) firstOutputUs = info.presentationTimeUs
                        retainedOutput?.let { codec.releaseOutputBuffer(it, false) }
                        retainedOutput = null
                        if (presenting()) codec.releaseOutputBuffer(index, true)
                        else retainedOutput = index
                    } catch (_: Exception) { fail() }
                }
                override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {}
                override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) { fail() }
            }, handler)
            val features = decoder.codecInfo.getCapabilitiesForType(mime)
            if (features.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)) {
                format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            }
            decoder.configure(format, surface, null, 0)
            decoder.setOnFrameRenderedListener({ _, _, _ -> confirmFrame() }, handler)
            decoder.start()
        } catch (error: Exception) { close(); throw error }
    }
    // Before API 34 MediaCodec may omit a frame notification. TextureView
    // reports the output PTS in ns. The core's PTS increases across display
    // changes, so a late update from the previous decoder cannot unlock input.
    fun surfaceUpdated(texture: SurfaceTexture) {
        val first = firstOutputUs ?: return
        if (texture.timestamp / 1000 >= first) handler.post { confirmFrame() }
    }
    private fun confirmFrame() {
        if (closed || broken) return
        val notify = onFirstFrame ?: return
        onFirstFrame = null
        firstOutputUs = null
        codec?.setOnFrameRenderedListener(null, null)
        notify(this)
    }
    fun readiness(): Int = lock.withLock {
        if (closed || broken) -1 else if (packets.size >= 2) 1 else 0
    }
    fun resumePresentation() {
        handler.post {
            if (closed || broken || !presenting()) return@post
            try {
                retainedOutput?.let { codec?.releaseOutputBuffer(it, true) }
                retainedOutput = null
            } catch (_: Exception) { fail() }
        }
    }
    fun write(bytes: ByteArray, stamp: Long): Int {
        if (bytes.isEmpty() || bytes.size > ClientContract.maxPictureBytes) return -1
        lock.withLock {
            if (closed || broken) return -1
            if (packets.size >= 2) return 1
            packets.addLast(Packet(bytes, stamp / 10))
        }
        return if (handler.post { pump() }) 0 else -1
    }
    private fun pump() {
        try {
            while (!closed && !broken) {
                val next = lock.withLock {
                    if (inputs.isEmpty() || packets.isEmpty()) return
                    val pair = inputs.removeFirst() to packets.removeFirst()
                    pair
                }
                val decoder = codec ?: return
                val buffer = decoder.getInputBuffer(next.first) ?: error("decoder_unavailable")
                buffer.clear(); buffer.put(next.second.bytes)
                decoder.queueInputBuffer(next.first, 0, next.second.bytes.size, next.second.stamp, 0)
            }
        } catch (_: Exception) { fail() }
    }
    private fun fail() {
        lock.withLock {
            if (closed || broken) return
            broken = true; packets.clear()
        }
        // Rust observes readiness() == -1 and owns the bounded decoder reset
        // and codec fallback. Native callbacks must not cancel that session.
    }
    override fun close() {
        lock.withLock {
            if (closed) return
            closed = true; packets.clear(); inputs.clear()
        }
        handler.post {
            val decoder = codec; codec = null
            retainedOutput = null
            try { decoder?.stop() } catch (_: IllegalStateException) { /* Already stopped. */ }
            try { decoder?.release() } catch (_: IllegalStateException) { /* Already stopped. */ }
            thread.quitSafely()
        }
        if (Thread.currentThread() !== thread) thread.join(2000)
    }
}
