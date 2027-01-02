package org.netgo.client

import android.graphics.Matrix
import android.view.TextureView

// TextureView motion events are in physical pixels. The wire endpoints name
// the first and last pixels of the scaled image, including after a pan.
internal fun remoteAxis(value: Float, extent: Int, scale: Float, offset: Float): Float {
    val start = offset - extent * (scale - 1f) / 2f
    return ((value - start) / remoteSpan(extent, scale)).coerceIn(0f, 1f)
}

internal fun remoteSpan(extent: Int, scale: Float) = (extent * scale - 1f).coerceAtLeast(1f)

// Presentation-only zoom; pointer coordinates always map back to the remote image.
internal class RemoteViewport(private val view: TextureView) {
    var scale = 1f
        private set
    private var offsetX = 0f
    private var offsetY = 0f

    fun x(value: Float) = remoteAxis(value, view.width, scale, offsetX)
    fun y(value: Float) = remoteAxis(value, view.height, scale, offsetY)

    fun zoom(factor: Float, focusX: Float, focusY: Float) {
        val next = (scale * factor).coerceIn(1f, 4f)
        val ratio = next / scale
        offsetX = focusX - view.width / 2f - (focusX - view.width / 2f - offsetX) * ratio
        offsetY = focusY - view.height / 2f - (focusY - view.height / 2f - offsetY) * ratio
        scale = next
        refresh()
    }

    fun pan(dx: Float, dy: Float) {
        offsetX += dx
        offsetY += dy
        refresh()
    }

    fun reset() {
        scale = 1f
        offsetX = 0f
        offsetY = 0f
        refresh()
    }

    fun refresh() {
        offsetX = offsetX.coerceIn(-view.width * (scale - 1) / 2, view.width * (scale - 1) / 2)
        offsetY = offsetY.coerceIn(-view.height * (scale - 1) / 2, view.height * (scale - 1) / 2)
        view.setTransform(Matrix().apply {
            setScale(scale, scale, view.width / 2f, view.height / 2f)
            postTranslate(offsetX, offsetY)
        })
    }
}
