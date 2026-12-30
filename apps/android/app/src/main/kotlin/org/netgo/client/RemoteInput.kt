package org.netgo.client

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import org.json.JSONObject
import kotlin.math.roundToInt
import kotlin.math.abs
import kotlin.math.hypot

// Platform events end here; wire batching and held-key cleanup belong to the
// shared input queue. View focus keeps local text fields and navigation local.
internal class RemoteInput(private val view: View, private val viewport: RemoteViewport, private val session: () -> NativeRemote?) {
    private var pad = false
    private var pointerSensitivity = 1f
    private var scrollSensitivity = 1f
    private val wheelInput = RemoteWheel()
    private var pointX = 0.5f
    private var pointY = 0.5f
    private var lastX = 0f
    private var lastY = 0f
    private var distance = 0f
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
    private var gesture = Gesture.PENDING
    private enum class Gesture { PENDING, SCROLL, VIEWPORT }
    private val buttonMap = listOf(MotionEvent.BUTTON_PRIMARY to 1, MotionEvent.BUTTON_SECONDARY to 2, MotionEvent.BUTTON_TERTIARY to 3)
    private fun canInput() = session()?.capabilities?.and(ClientContract.input) == ClientContract.input
    private fun send(event: JSONObject) = canInput() && session()?.send(event) == true
    private val hold = Runnable {
        if (tracking && !scrolling && canInput()) {
            if (!pad) position(viewport.x(downX), viewport.y(downY))
            buttons(MotionEvent.BUTTON_PRIMARY)
        }
    }
    fun setTrackpad(enabled: Boolean) {
        if (pad == enabled) return
        release()
        pad = enabled
    }
    fun setSensitivity(pointer: Float, scroll: Float) {
        pointerSensitivity = if (pointer.isFinite()) pointer.coerceIn(0.5f, 2f) else 1f
        scrollSensitivity = if (scroll.isFinite()) scroll.coerceIn(0.5f, 2f) else 1f
    }
    fun release() {
        view.removeCallbacks(hold)
        tracking = false
        buttons = 0; scrolling = false
        wheelInput.reset()
        session()?.send(JSONObject().put("type", "release"))
    }
    private fun move(event: MotionEvent) {
        position(viewport.x(event.x), viewport.y(event.y))
    }
    private fun position(x: Float, y: Float) {
        pointX = x.coerceIn(0f, 1f)
        pointY = y.coerceIn(0f, 1f)
        send(JSONObject().put("type", "move").put("x", (pointX * 65535).roundToInt()).put("y", (pointY * 65535).roundToInt()))
    }
    private fun buttons(next: Int) {
        for ((mask, code) in buttonMap) {
            if ((buttons xor next) and mask != 0 && !send(JSONObject().put("type", "button").put("button", code).put("down", next and mask != 0))) {
                release()
                return
            }
        }
        buttons = next
    }
    private fun wheel(delta: Float, horizontal: Boolean = false) {
        val amount = wheelInput.take(delta * scrollSensitivity, horizontal)
        if (amount != 0 && session()?.wheel(amount, horizontal) != true) release()
    }
    fun touch(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) view.requestFocus()
        if (event.actionMasked == MotionEvent.ACTION_CANCEL) { release(); return true }
        if (event.isFromSource(InputDevice.SOURCE_MOUSE)) {
            if (!canInput()) return false
            move(event)
            buttons(if (event.actionMasked == MotionEvent.ACTION_UP) 0 else event.buttonState)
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
                gesture = Gesture.PENDING
            } else if (event.actionMasked == MotionEvent.ACTION_MOVE) {
                if (abs(nextSpan / initialSpan - 1f) > 0.05f) gesture = Gesture.VIEWPORT
                if (gesture == Gesture.PENDING && hypot(x - initialX, y - initialY) > touchSlop) {
                    gesture = if (viewport.scale > 1.01f) Gesture.VIEWPORT else Gesture.SCROLL
                }
                when (gesture) {
                    Gesture.VIEWPORT -> { viewport.zoom(nextSpan / span, x, y); viewport.pan(x - scrollX, y - scrollY) }
                    Gesture.SCROLL -> if (canInput()) {
                        val scale = 3f / view.resources.displayMetrics.density
                        wheel((y - scrollY) * scale)
                        wheel((x - scrollX) * scale, true)
                    }
                    Gesture.PENDING -> {}
                }
            }
            scrollX = x; scrollY = y; span = nextSpan
            return true
        }
        if (scrolling) {
            if (event.actionMasked == MotionEvent.ACTION_UP) release()
            return true
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                tracking = true; distance = 0f
                downX = event.x; downY = event.y
                view.postDelayed(hold, android.view.ViewConfiguration.getLongPressTimeout().toLong())
            }
            MotionEvent.ACTION_MOVE -> if (tracking) {
                val dx = event.x - lastX
                val dy = event.y - lastY
                distance += hypot(dx, dy)
                if (distance > touchSlop) {
                    view.removeCallbacks(hold)
                    if (pad) position(pointX + dx * pointerSensitivity / (view.width.coerceAtLeast(1) * viewport.scale),
                        pointY + dy * pointerSensitivity / (view.height.coerceAtLeast(1) * viewport.scale))
                    else {
                        if (buttons == 0) { position(viewport.x(downX), viewport.y(downY)); buttons(MotionEvent.BUTTON_PRIMARY) }
                        move(event)
                    }
                }
            }
            MotionEvent.ACTION_UP -> {
                view.removeCallbacks(hold)
                if (tracking && canInput()) {
                    if (!pad) move(event)
                    if (buttons != 0) buttons(0)
                    else if (distance <= touchSlop) { if (pad) position(pointX, pointY); session()?.click(1); view.performClick() }
                }
                tracking = false
            }
        }
        lastX = event.x; lastY = event.y
        return true
    }
    fun motion(event: MotionEvent): Boolean {
        if (session()?.capabilities?.and(ClientContract.input) != ClientContract.input || !event.isFromSource(InputDevice.SOURCE_MOUSE)) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_SCROLL -> {
                move(event)
                wheel(event.getAxisValue(MotionEvent.AXIS_VSCROLL) * 120)
                wheel(event.getAxisValue(MotionEvent.AXIS_HSCROLL) * 120, true)
            }
            MotionEvent.ACTION_HOVER_MOVE -> move(event)
            MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> { move(event); buttons(event.buttonState) }
            else -> return false
        }
        return true
    }
    fun key(event: KeyEvent): Boolean {
        if (session()?.capabilities?.and(ClientContract.input) != ClientContract.input || (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP)) return false
        val code = remoteKey(event.keyCode) ?: return false
        val extended = remoteKeyExtended(code, event.keyCode == KeyEvent.KEYCODE_NUMPAD_ENTER)
        if (!send(JSONObject().put("type", "key").put("code", code).put("extended", extended).put("down", event.action == KeyEvent.ACTION_DOWN))) {
            release()
            viewerMessage.value = "按键尚未发送，请重试"
        }
        return true
    }
}

internal fun remoteKeyExtended(code: Int, keypadEnter: Boolean = false): Boolean =
    keypadEnter || code in 33..40 || code in 45..46 || code in 91..93 ||
        code == 111 || code == 144 || code == 163 || code == 165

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
