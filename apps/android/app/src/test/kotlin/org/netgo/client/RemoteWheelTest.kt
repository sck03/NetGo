package org.netgo.client

import org.junit.Assert.assertEquals
import org.junit.Test
import kotlin.math.roundToInt

class RemoteWheelTest {
    @Test fun nativePixelsRoundTripAcrossTheWholePicture() {
        for (extent in listOf(720, 1080, 1280, 1920, 2560, 3840)) {
            for (pixel in 0 until extent) {
                val wire = (remoteAxis(pixel.toFloat(), extent, 1f, 0f) * 65535).roundToInt()
                assertEquals(pixel, (wire * (extent - 1) + 32767) / 65535)
            }
        }
        assertEquals(0f, remoteAxis(0f, 400, 2f, 200f))
        assertEquals(1f, remoteAxis(399f, 400, 2f, -200f))
        assertEquals(0f, remoteAxis(-5f, 400, 1f, 0f))
        assertEquals(1f, remoteAxis(401f, 400, 1f, 0f))
    }

    @Test fun commitsToOneTwoFingerModeUntilLift() {
        val waiting = TwoFingerMode.PENDING
        assertEquals(waiting, waiting.resolve(1.02f, 4f, 5f, 1f))
        val scroll = waiting.resolve(1.02f, 6f, 5f, 1f)
        assertEquals(TwoFingerMode.SCROLL, scroll)
        assertEquals(scroll, scroll.resolve(1.25f, 15f, 5f, 1f))
        val zoom = waiting.resolve(1.12f, 3f, 5f, 1f)
        assertEquals(TwoFingerMode.VIEWPORT, zoom)
        assertEquals(zoom, zoom.resolve(1f, 20f, 5f, 1f))
        assertEquals(zoom, waiting.resolve(1f, 20f, 5f, 2f))
    }
    @Test fun retainsFractionalStepsOnIndependentAxes() {
        val wheel = RemoteWheel()
        assertEquals(0, wheel.take(0.4f, false))
        assertEquals(0, wheel.take(-0.6f, true))
        assertEquals(1, wheel.take(0.7f, false))
        assertEquals(-1, wheel.take(-0.5f, true))
        wheel.reset()
        assertEquals(0, wheel.take(0.9f, false))
    }
    @Test fun rejectsNonFiniteInputAndDropsExcessBeyondOneEvent() {
        val wheel = RemoteWheel()
        assertEquals(0, wheel.take(Float.NaN, false))
        assertEquals(0, wheel.take(Float.POSITIVE_INFINITY, true))
        assertEquals(1200, wheel.take(5000f, false))
        assertEquals(0, wheel.take(0f, false))
        assertEquals(-1200, wheel.take(-5000f, true))
    }
}
