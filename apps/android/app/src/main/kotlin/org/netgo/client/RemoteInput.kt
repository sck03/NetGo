package org.netgo.client

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import org.json.JSONObject
import kotlin.math.roundToInt

// Platform events end here; wire batching and held-key cleanup belong to the
// shared input queue. View focus keeps local text fields and navigation local.
internal class RemoteInput(private val view: View, private val session: () -> NativeRemote?) {
    private var pad = false
    private var pointX = 0.5f
    private var pointY = 0.5f
    private var lastX = 0f
    private var lastY = 0f
    private var distance = 0f
    private var tracking = false
    private val touchSlop = android.view.ViewConfiguration.get(view.context).scaledTouchSlop
    private var buttons = 0
    private var scrollX = 0f
    private var scrollY = 0f
    private var scrolling = false
    private val buttonMap = listOf(MotionEvent.BUTTON_PRIMARY to 1, MotionEvent.BUTTON_SECONDARY to 2, MotionEvent.BUTTON_TERTIARY to 3)
    private fun send(event: JSONObject) = session()?.send(event) == true
    fun setTrackpad(enabled: Boolean) {
        if (pad == enabled) return
        release()
        pad = enabled
    }
    fun release() {
        tracking = false
        buttons = 0; scrolling = false
        session()?.send(JSONObject().put("type", "release"))
    }
    private fun move(event: MotionEvent) {
        position(event.x / view.width.coerceAtLeast(1), event.y / view.height.coerceAtLeast(1))
    }
    private fun position(x: Float, y: Float) {
        pointX = x.coerceIn(0f, 1f)
        pointY = y.coerceIn(0f, 1f)
        send(JSONObject().put("type", "move").put("x", (pointX * 65535).roundToInt()).put("y", (pointY * 65535).roundToInt()))
    }
    private fun trackpad(event: MotionEvent) {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            tracking = true
            distance = 0f
        } else if (tracking) {
            val dx = event.x - lastX
            val dy = event.y - lastY
            distance += kotlin.math.hypot(dx, dy)
            if (distance > touchSlop) {
                position(pointX + dx / view.width.coerceAtLeast(1), pointY + dy / view.height.coerceAtLeast(1))
            }
            if (event.actionMasked == MotionEvent.ACTION_UP) {
                tracking = false
                if (distance <= touchSlop) {
                    position(pointX, pointY)
                    session()?.click(1)
                    view.performClick()
                }
            }
        }
        lastX = event.x
        lastY = event.y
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
        val amount = delta.roundToInt().coerceIn(-1200, 1200)
        if (amount != 0) session()?.wheel(amount, horizontal)
    }
    fun touch(event: MotionEvent): Boolean {
        if (session()?.capabilities?.and(ClientContract.input) != ClientContract.input) return false
        if (event.actionMasked == MotionEvent.ACTION_DOWN) view.requestFocus()
        if (event.actionMasked == MotionEvent.ACTION_CANCEL) { release(); return true }
        if (event.isFromSource(InputDevice.SOURCE_MOUSE)) {
            move(event)
            buttons(if (event.actionMasked == MotionEvent.ACTION_UP) 0 else event.buttonState)
            return true
        }
        if (event.pointerCount > 1) {
            val x = (event.getX(0) + event.getX(1)) / 2
            val y = (event.getY(0) + event.getY(1)) / 2
            if (!scrolling) { release(); scrolling = true }
            else if (event.actionMasked == MotionEvent.ACTION_MOVE) {
                val scale = 3f / view.resources.displayMetrics.density
                wheel((y - scrollY) * scale)
                wheel((x - scrollX) * scale, true)
            }
            scrollX = x; scrollY = y
            return true
        }
        if (scrolling) {
            if (event.actionMasked == MotionEvent.ACTION_UP) release()
            return true
        }
        if (pad) { trackpad(event); return true }
        move(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> buttons(MotionEvent.BUTTON_PRIMARY)
            MotionEvent.ACTION_UP -> { buttons(0); view.performClick() }
        }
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
        val extended = code in 33..40 || code == 45 || code == 46 || code == 91 || code == 92 || code == 111 || code == 144 || code == 163 || code == 165 || event.keyCode == KeyEvent.KEYCODE_NUMPAD_ENTER
        if (!send(JSONObject().put("type", "key").put("code", code).put("extended", extended).put("down", event.action == KeyEvent.ACTION_DOWN))) {
            release()
            viewerMessage.value = "按键尚未发送，请重试"
        }
        return true
    }
}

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
