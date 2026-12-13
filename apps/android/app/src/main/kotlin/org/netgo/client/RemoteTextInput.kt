package org.netgo.client

import androidx.compose.runtime.*
import androidx.compose.ui.text.input.TextFieldValue
import kotlinx.coroutines.*
import org.json.JSONObject

internal class RemoteTextInput(private val scope: CoroutineScope) {
    var value by mutableStateOf(TextFieldValue())
    var pending by mutableStateOf(false)
        private set
    private var sequence = 0L
    private var submitted = ""
    private var timeout: Job? = null

    fun send(remote: NativeRemote?) {
        if (pending || value.text.isEmpty()) return
        val id = ++sequence
        if (remote?.send(JSONObject().put("type", "text").put("text", value.text).put("id", id)) != true) {
            NetGoRuntime.message.value = "文字尚未发送，连接或输入队列繁忙，请重试"
            return
        }
        submitted = value.text
        pending = true
        NetGoRuntime.message.value = "文字已排队，等待对方执行"
        timeout = scope.launch {
            // Cover both bounded queues and the native acknowledgement deadline.
            delay(11000)
            if (pending && sequence == id) {
                reset()
                NetGoRuntime.message.value = "尚未收到输入结果；请检查远端后再重试，文字已保留"
            }
        }
    }

    fun receive(event: JSONObject) {
        val matches = pending && event.optLong("id") == sequence
        if (event.has("id") && !matches) return
        if (event.has("error")) NetGoRuntime.message.value =
            if (event.optString("error") == "remote_input_unsupported") "对方键盘布局不支持这次输入；可尝试发送剪贴板"
            else "输入已中断，可能已输入部分文字；请检查远端后再重试"
        else if (matches) {
            if (value.text == submitted) value = TextFieldValue()
            NetGoRuntime.message.value = "文字已输入"
        }
        if (matches) reset()
    }

    fun interrupt() {
        if (!pending) return
        reset()
        NetGoRuntime.message.value = "输入已中断，文字已保留。请检查远端后再重试"
    }

    private fun reset() { timeout?.cancel(); timeout = null; pending = false; submitted = "" }
}
