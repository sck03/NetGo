package org.netgo.client

import android.content.Context
import android.graphics.SurfaceTexture
import android.view.KeyEvent
import android.view.Surface
import android.view.TextureView

// The native session owns the decoder; the view owns its presentation surface.
// A document picker temporarily detaches presentation without revoking consent.
internal class RemoteDisplay(
    context: Context,
    private val picking: () -> Boolean,
    private val start: (Surface) -> Unit,
    private val session: () -> NativeRemote?
) : TextureView(context), TextureView.SurfaceTextureListener {
    private var retained: SurfaceTexture? = null
    private val input = RemoteInput(this, session)
    init {
        surfaceTextureListener = this
        isFocusableInTouchMode = true
        setOnTouchListener { _, event -> input.touch(event) }
        setOnGenericMotionListener { _, event -> input.motion(event) }
        onFocusChangeListener = android.view.View.OnFocusChangeListener { _, focused -> if (!focused) input.release() }
    }
    override fun dispatchKeyEvent(event: KeyEvent): Boolean = input.key(event) || super.dispatchKeyEvent(event)
    override fun onWindowFocusChanged(hasWindowFocus: Boolean) { super.onWindowFocusChanged(hasWindowFocus); if (!hasWindowFocus) input.release() }
    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        val saved = retained
        if (saved != null && saved !== texture) setSurfaceTexture(saved)
        retained = null
        if (session()?.isActive == true) session()?.presenting = true
        else start(Surface(saved ?: texture))
    }
    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        input.release()
        session()?.presenting = false
        if (picking() && session()?.isActive == true) { retained = texture; return false }
        session()?.stop()
        return true
    }
    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {}
    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {}
    fun release() { session()?.stop(); retained?.release(); retained = null }
}
