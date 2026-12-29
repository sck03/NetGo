package org.netgo.client

import android.graphics.Matrix
import android.view.TextureView

// Presentation-only zoom; pointer coordinates always map back to the remote image.
internal class RemoteViewport(private val view: TextureView) {
    var scale = 1f
        private set
    private var offsetX = 0f
    private var offsetY = 0f

    fun x(value: Float) = ((value - view.width / 2f - offsetX) / scale + view.width / 2f) / view.width.coerceAtLeast(1)
    fun y(value: Float) = ((value - view.height / 2f - offsetY) / scale + view.height / 2f) / view.height.coerceAtLeast(1)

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
