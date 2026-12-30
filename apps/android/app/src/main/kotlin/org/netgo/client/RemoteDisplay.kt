package org.netgo.client

import android.content.Context
import android.graphics.SurfaceTexture
import android.view.KeyEvent
import android.view.TextureView

// Presentation attaches to a session-owned surface across Activity recreation.
internal class RemoteDisplay(
    context: Context,
    private val state: RemoteSessionState
) : TextureView(context), TextureView.SurfaceTextureListener {
    private val owner = Any()
    private val viewport = RemoteViewport(this)
    private var viewportRevision = 0
    private val input = RemoteInput(this, viewport) { state.remote }
    init {
        surfaceTextureListener = this
        isFocusableInTouchMode = true
        setOnTouchListener { _, event -> input.touch(event) }
        setOnGenericMotionListener { _, event -> input.motion(event) }
        onFocusChangeListener = android.view.View.OnFocusChangeListener { _, focused -> if (!focused) input.release() }
    }
    fun setTrackpad(enabled: Boolean) = input.setTrackpad(enabled)
    fun setSensitivity(pointer: Float, scroll: Float) = input.setSensitivity(pointer, scroll)
    fun resetViewport(revision: Int) {
        if (viewportRevision != revision) {
            input.release()
            viewportRevision = revision
            viewport.reset()
        }
    }
    fun setInputEnabled(enabled: Boolean) {
        if (isEnabled != enabled) { input.release(); isEnabled = enabled }
    }
    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        super.onSizeChanged(width, height, oldWidth, oldHeight)
        if (oldWidth > 0 && oldHeight > 0 && (width != oldWidth || height != oldHeight)) input.release()
        viewport.refresh()
    }
    override fun dispatchKeyEvent(event: KeyEvent): Boolean = (isEnabled && input.key(event)) || super.dispatchKeyEvent(event)
    override fun onWindowFocusChanged(hasWindowFocus: Boolean) { super.onWindowFocusChanged(hasWindowFocus); if (!hasWindowFocus) input.release() }
    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        val saved = state.attach(owner, texture)
        if (saved !== texture) setSurfaceTexture(saved)
    }
    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        input.release()
        state.detach(owner)
        // The session releases its texture after both presentation and native
        // decoding have detached. TextureView must never release it itself.
        return false
    }
    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) { viewport.refresh() }
    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {}
    fun release() { input.release(); state.detach(owner) }
}
