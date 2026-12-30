package org.netgo.client

// Preserve high-resolution wheel input independently on each axis, without
// accumulating excess movement beyond one protocol event's budget.
internal class RemoteWheel {
    private var x = 0f
    private var y = 0f
    fun reset() { x = 0f; y = 0f }
    fun take(delta: Float, horizontal: Boolean): Int {
        if (!delta.isFinite()) return 0
        val total = ((if (horizontal) x else y) + delta).coerceIn(-1200f, 1200f)
        val whole = total.toInt()
        if (horizontal) x = total - whole else y = total - whole
        return whole
    }
}
