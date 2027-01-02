package org.netgo.client

import androidx.compose.runtime.*
import androidx.compose.ui.text.input.TextFieldValue
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject

internal class RemoteTextInput(
    private val scope: CoroutineScope, private val viewerMessage: MutableStateFlow<String>
) {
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
            viewerMessage.value = "文字尚未发送，连接或输入队列繁忙，请重试"
            return
        }
        submitted = value.text
        pending = true
        viewerMessage.value = "文字已排队，等待对方执行"
        timeout = scope.launch {
            // Cover both bounded queues and the native acknowledgement deadline.
            delay(30000)
            if (pending && sequence == id) {
                reset()
                viewerMessage.value = "尚未收到输入结果；请检查远端后再重试，文字已保留"
            }
        }
    }

    fun receive(event: JSONObject) {
        val matches = pending && event.optLong("id") == sequence
        if (event.has("id") && !matches) return
        if (matches && event.has("error") && event.has("processed") && value.text == submitted) {
            val count = event.optLong("processed", -1)
            val length = submitted.codePointCount(0, submitted.length)
            if (count in 0L..length.toLong()) {
                value = TextFieldValue(submitted.substring(submitted.offsetByCodePoints(0, count.toInt())))
            }
        }
        if (event.has("error")) viewerMessage.value =
            if (event.optString("error") == "remote_input_unsupported") "对方键盘布局不支持这次输入；可尝试发送剪贴板"
            else if (matches && event.has("processed")) "输入已中断，已保留未完成文字；请检查远端后再重试"
            else "输入已中断，可能已输入部分文字；请检查远端后再重试"
        else if (matches) {
            if (value.text == submitted) value = TextFieldValue()
            viewerMessage.value = "文字已输入"
        }
        if (matches) reset()
    }

    fun interrupt() {
        if (!pending) return
        reset()
        viewerMessage.value = "输入已中断，文字已保留。请检查远端后再重试"
    }

    private fun reset() { timeout?.cancel(); timeout = null; pending = false; submitted = "" }
}
