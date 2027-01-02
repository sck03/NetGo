package org.netgo.client

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.roundToInt
import kotlin.math.abs
import kotlin.math.hypot

// Platform events end here; wire batching and held-key cleanup belong to the
// shared input queue. View focus keeps local text fields and navigation local.
internal class RemoteInput(private val view: View, private val viewport: RemoteViewport, private val state: RemoteSessionState) {
    private var pad = false
    private var pointerSensitivity = 1f
    private var scrollSensitivity = 1f
    private val wheelInput = RemoteWheel()
    private var pointX = 0.5f
    private var pointY = 0.5f
    private var sentX = -1
    private var sentY = -1
    // Cancelling a gesture clears move deduplication. An overlay may still
    // click the last accepted position until the surface or display changes.
    private var deduplicate = false
    private var lastX = 0f
    private var lastY = 0f
    private var moved = false
    private var tracking = false
    private var downX = 0f
    private var downY = 0f
    private val touchSlop = android.view.ViewConfiguration.get(view.context).scaledTouchSlop
    private var buttons = 0
    private var scrollX = 0f
    private var scrollY = 0f
    private var scrolling = false
    private var span = 1f
    private var initialSpan = 1f
    private var initialX = 0f
    private var initialY = 0f
    private var gesture = TwoFingerMode.PENDING
    private val buttonMap = listOf(MotionEvent.BUTTON_PRIMARY to 1, MotionEvent.BUTTON_SECONDARY to 2, MotionEvent.BUTTON_TERTIARY to 3)
    private fun canInput() = view.isEnabled && view.hasWindowFocus() && state.ownsInput(this)
        && state.inputReady && state.remote?.presenting == true
    private fun submit(events: JSONArray): Boolean {
        if (!canInput()) return false
        if (state.remote?.send(events) == true) return true
        release()
        state.viewerMessage.value = "操作尚未发送，已松开按键，请重试"
        return false
    }
    private val hold = Runnable {
        if (tracking && !moved && !scrolling && canInput() && !state.rightClickPending) {
            if (!pad) position(viewport.x(downX), viewport.y(downY))
            pointer(MotionEvent.BUTTON_PRIMARY)
        }
    }
    fun setTrackpad(enabled: Boolean) {
        if (pad == enabled) return
        invalidatePointer()
        pad = enabled
    }
    fun setSensitivity(pointer: Float, scroll: Float) {
        pointerSensitivity = if (pointer.isFinite()) pointer.coerceIn(0.5f, 2f) else 1f
        scrollSensitivity = if (scroll.isFinite()) scroll.coerceIn(0.5f, 2f) else 1f
    }
    fun release() {
        if (state.ownsInput(this)) state.releaseInput() else cancelGesture()
    }
    fun invalidatePointer() {
        sentX = -1
        sentY = -1
        pointX = 0.5f
        pointY = 0.5f
        release()
    }
    fun cancelGesture() {
        view.removeCallbacks(hold)
        tracking = false
        deduplicate = false
        buttons = 0; scrolling = false
        wheelInput.reset()
    }
    private fun move(event: MotionEvent) {
        position(viewport.x(event.x), viewport.y(event.y))
    }
    private fun invalidPosition(event: MotionEvent) =
        !event.x.isFinite() || !event.y.isFinite() ||
            (event.pointerCount > 1 && (!event.getX(1).isFinite() || !event.getY(1).isFinite()))
    private fun position(x: Float, y: Float) {
        pointX = x.coerceIn(0f, 1f)
        pointY = y.coerceIn(0f, 1f)
    }
    private val x get() = (pointX * 65535).roundToInt()
    private val y get() = (pointY * 65535).roundToInt()
    private fun location() = JSONObject().put("type", "move").put("x", x).put("y", y)
    private fun sendAtPointer(batch: JSONArray): Boolean {
        sentX = -1
        sentY = -1
        if (!submit(batch)) return false
        deduplicate = true
        sentX = x
        sentY = y
        return true
    }
    private fun button(code: Int, down: Boolean) =
        JSONObject().put("type", "button").put("button", code).put("down", down)
    private fun click(code: Int) = JSONArray().put(location()).put(button(code, true)).put(button(code, false))
    fun clickFromTools(code: Int) = sendFromTools(click(code))
    fun scrollFromTools(delta: Int) = sendFromTools(JSONArray().put(location())
        .put(JSONObject().put("type", "wheel").put("delta", delta.coerceIn(-1200, 1200)).put("horizontal", false)))
    private fun sendFromTools(batch: JSONArray): Boolean {
        if (!state.ownsInput(this)) return false
        val session = state.remote ?: return false
        val positioned = sentX == x && sentY == y
        if (!state.releaseInput() || !positioned || !view.isAttachedToWindow || !view.hasWindowFocus() ||
            !state.ownsInput(this) || state.remote !== session || !state.inputReady) return false
        return session.send(batch)
    }
    // Position and transitions are one logical input. Never click at the previous
    // cursor position if a preceding move was rejected or coalesced.
    private fun pointer(next: Int = buttons): Boolean {
        if (deduplicate && next == buttons && x == sentX && y == sentY) return true
        val batch = JSONArray().put(location())
        for ((mask, code) in buttonMap) {
            if ((buttons xor next) and mask != 0) batch.put(button(code, next and mask != 0))
        }
        if (!sendAtPointer(batch)) return false
        buttons = next
        return true
    }
    private fun scroll(vertical: Float, horizontal: Float) {
        val batch = JSONArray().put(location())
        fun axis(delta: Float, side: Boolean) {
            val amount = wheelInput.take(delta * scrollSensitivity, side)
            if (amount != 0) batch.put(JSONObject().put("type", "wheel").put("delta", amount).put("horizontal", side))
        }
        axis(vertical, false)
        axis(horizontal, true)
        if (batch.length() > 1) sendAtPointer(batch)
    }
    fun touch(event: MotionEvent): Boolean {
        if (!state.ownsInput(this) || state.remote?.presenting != true) return false
        if (event.actionMasked == MotionEvent.ACTION_DOWN) view.requestFocus()
        if (event.actionMasked == MotionEvent.ACTION_CANCEL || invalidPosition(event)) { release(); return true }
        if (event.isFromSource(InputDevice.SOURCE_MOUSE)) {
            if (!canInput()) return false
            move(event)
            pointer(if (event.actionMasked == MotionEvent.ACTION_UP) 0 else event.buttonState)
            return true
        }
        if (event.pointerCount > 1) {
            val x = (event.getX(0) + event.getX(1)) / 2
            val y = (event.getY(0) + event.getY(1)) / 2
            val nextSpan = hypot(event.getX(0) - event.getX(1), event.getY(0) - event.getY(1)).coerceAtLeast(1f)
            if (!scrolling) {
                release()
                scrolling = true
                initialSpan = nextSpan; initialX = x; initialY = y
                gesture = TwoFingerMode.PENDING
                scrollX = x; scrollY = y; span = nextSpan
            } else if (event.actionMasked == MotionEvent.ACTION_MOVE) {
                gesture = gesture.resolve(nextSpan / initialSpan, hypot(x - initialX, y - initialY),
                    touchSlop.toFloat(), viewport.scale)
                when (gesture) {
                    TwoFingerMode.PENDING -> return true
                    TwoFingerMode.VIEWPORT -> {
                        sentX = -1; sentY = -1
                        viewport.zoom(nextSpan / span, scrollX, scrollY)
                        viewport.pan(x - scrollX, y - scrollY)
                    }
                    TwoFingerMode.SCROLL -> if (canInput()) {
                        val scale = 3f / view.resources.displayMetrics.density
                        if (!pad) position(viewport.x(initialX), viewport.y(initialY))
                        scroll((y - scrollY) * scale, (x - scrollX) * scale)
                    }
                }
                scrollX = x; scrollY = y; span = nextSpan
            }
            return true
        }
        if (scrolling) {
            if (event.actionMasked == MotionEvent.ACTION_UP) { scrolling = false; wheelInput.reset() }
            return true
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                tracking = canInput(); moved = false
                downX = event.x; downY = event.y
                if (tracking) view.postDelayed(hold, android.view.ViewConfiguration.getLongPressTimeout().toLong())
            }
            MotionEvent.ACTION_MOVE -> if (tracking) {
                val continuing = moved || buttons != 0
                val dx = event.x - if (continuing) lastX else downX
                val dy = event.y - if (continuing) lastY else downY
                if (hypot(event.x - downX, event.y - downY) > touchSlop) moved = true
                if (moved || buttons != 0) {
                    view.removeCallbacks(hold)
                    if (state.rightClickPending) {
                        state.rightClickPending = false
                        tracking = false
                        return true
                    }
                    if (pad) {
                        position(pointX + dx * pointerSensitivity / remoteSpan(view.width, viewport.scale),
                            pointY + dy * pointerSensitivity / remoteSpan(view.height, viewport.scale))
                    } else {
                        if (buttons == 0) {
                            position(viewport.x(downX), viewport.y(downY))
                            if (!pointer(MotionEvent.BUTTON_PRIMARY)) return true
                        }
                        move(event)
                    }
                    pointer()
                }
            }
            MotionEvent.ACTION_UP -> {
                view.removeCallbacks(hold)
                if (tracking && canInput()) {
                    if (!pad) move(event)
                    if (buttons != 0) pointer(0)
                    else if (!moved && hypot(event.x - downX, event.y - downY) <= touchSlop) {
                        val code = if (state.rightClickPending) 2 else 1
                        state.rightClickPending = false
                        if (sendAtPointer(click(code))) view.performClick()
                    }
                }
                tracking = false
            }
        }
        lastX = event.x; lastY = event.y
        return true
    }
    fun motion(event: MotionEvent): Boolean {
        if (!canInput() || !event.isFromSource(InputDevice.SOURCE_MOUSE)) return false
        if (invalidPosition(event)) { release(); return true }
        when (event.actionMasked) {
            MotionEvent.ACTION_SCROLL -> {
                move(event)
                scroll(event.getAxisValue(MotionEvent.AXIS_VSCROLL) * 120, event.getAxisValue(MotionEvent.AXIS_HSCROLL) * 120)
            }
            MotionEvent.ACTION_HOVER_MOVE -> { move(event); pointer() }
            MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> { move(event); pointer(event.buttonState) }
            else -> return false
        }
        return true
    }
    fun key(event: KeyEvent): Boolean {
        if (!canInput() || (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP)) return false
        val code = remoteKey(event.keyCode) ?: return false
        val extended = remoteKeyExtended(code, event.keyCode == KeyEvent.KEYCODE_NUMPAD_ENTER)
        if (event.isCanceled) { release(); return true }
        if (!state.keyboardPlatform.supports(code)) {
            state.viewerMessage.value = remoteAccessMessage("remote_input_unsupported")
            return true
        }
        submit(JSONArray().put(JSONObject().put("type", "key").put("code", code)
            .put("extended", extended).put("down", event.action == KeyEvent.ACTION_DOWN)))
        return true
    }
}

// Lock the first intentional gesture until both fingers lift. Pending motion
// accumulates from the original centroid, including the first slop crossing.
internal enum class TwoFingerMode {
    PENDING, SCROLL, VIEWPORT;

    fun resolve(spanRatio: Float, travel: Float, slop: Float, scale: Float): TwoFingerMode = when {
        this != PENDING -> this
        abs(spanRatio - 1f) > 0.05f -> VIEWPORT
        travel <= slop -> PENDING
        scale > 1.01f -> VIEWPORT
        else -> SCROLL
    }
}

internal fun remoteKeyExtended(code: Int, keypadEnter: Boolean = false): Boolean =
    keypadEnter || code in KeyContract.extendedKeys

internal fun remoteKey(code: Int): Int? = when (code) {
    in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> 65 + code - KeyEvent.KEYCODE_A
    in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> 48 + code - KeyEvent.KEYCODE_0
    in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 -> 96 + code - KeyEvent.KEYCODE_NUMPAD_0
    KeyEvent.KEYCODE_NUMPAD_MULTIPLY -> 106
    KeyEvent.KEYCODE_NUMPAD_ADD -> 107
    KeyEvent.KEYCODE_NUMPAD_COMMA -> 108
    KeyEvent.KEYCODE_NUMPAD_SUBTRACT -> 109
    KeyEvent.KEYCODE_NUMPAD_DOT -> 110
    KeyEvent.KEYCODE_NUMPAD_DIVIDE -> 111
    KeyEvent.KEYCODE_NUM_LOCK -> 144
    KeyEvent.KEYCODE_NUMPAD_EQUALS -> 187
    in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 -> 112 + code - KeyEvent.KEYCODE_F1
    KeyEvent.KEYCODE_DEL -> 8
    KeyEvent.KEYCODE_TAB -> 9
    KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> 13
    KeyEvent.KEYCODE_SHIFT_LEFT -> 160
    KeyEvent.KEYCODE_SHIFT_RIGHT -> 161
    KeyEvent.KEYCODE_CTRL_LEFT -> 162
    KeyEvent.KEYCODE_CTRL_RIGHT -> 163
    KeyEvent.KEYCODE_ALT_LEFT -> 164
    KeyEvent.KEYCODE_ALT_RIGHT -> 165
    KeyEvent.KEYCODE_CAPS_LOCK -> 20
    KeyEvent.KEYCODE_ESCAPE -> 27
    KeyEvent.KEYCODE_SPACE -> 32
    KeyEvent.KEYCODE_PAGE_UP -> 33
    KeyEvent.KEYCODE_PAGE_DOWN -> 34
    KeyEvent.KEYCODE_MOVE_END -> 35
    KeyEvent.KEYCODE_MOVE_HOME -> 36
    KeyEvent.KEYCODE_DPAD_LEFT -> 37
    KeyEvent.KEYCODE_DPAD_UP -> 38
    KeyEvent.KEYCODE_DPAD_RIGHT -> 39
    KeyEvent.KEYCODE_DPAD_DOWN -> 40
    KeyEvent.KEYCODE_INSERT -> 45
    KeyEvent.KEYCODE_FORWARD_DEL -> 46
    KeyEvent.KEYCODE_META_LEFT -> 91
    KeyEvent.KEYCODE_META_RIGHT -> 92
    KeyEvent.KEYCODE_MENU -> 93
    KeyEvent.KEYCODE_SEMICOLON -> 186
    KeyEvent.KEYCODE_EQUALS -> 187
    KeyEvent.KEYCODE_COMMA -> 188
    KeyEvent.KEYCODE_MINUS -> 189
    KeyEvent.KEYCODE_PERIOD -> 190
    KeyEvent.KEYCODE_SLASH -> 191
    KeyEvent.KEYCODE_GRAVE -> 192
    KeyEvent.KEYCODE_LEFT_BRACKET -> 219
    KeyEvent.KEYCODE_BACKSLASH -> 220
    KeyEvent.KEYCODE_RIGHT_BRACKET -> 221
    KeyEvent.KEYCODE_APOSTROPHE -> 222
    else -> null
}
