package org.netgo.client

import org.junit.Assert.assertEquals
import org.junit.Test

class RemoteWheelTest {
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
