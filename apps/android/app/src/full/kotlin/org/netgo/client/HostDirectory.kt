package org.netgo.client

import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/** Owns only inventory work. Cancelling a search never disconnects the VPN or an existing viewer. */
internal class HostDirectory(
    private val scope: CoroutineScope,
    private val fetch: (String, () -> Boolean) -> String
) {
    private val state = MutableStateFlow(RemoteHostInventory())
    val inventory = state.asStateFlow()
    private var task: Job? = null

    @Synchronized fun clear() {
        state.value = RemoteHostInventory()
        task?.cancel()
        task = null
    }

    @Synchronized fun pause() {
        task?.cancel()
        task = null
        state.update { it.copy(pending = null) }
    }

    @Synchronized fun load(more: Boolean = false, search: String? = null) {
        val previous = state.value
        if (search == previous.search) return
        val loading = previous.begin(more, search ?: previous.search) ?: return
        val request = checkNotNull(loading.pending)
        state.value = loading
        task?.cancel()
        task = scope.launch {
            try {
                if (search != null) delay(250)
                val path = RemoteHostPage.path(request.after, request.search)
                val raw = fetch(path) { isActive && state.value.pending === request }
                ensureActive()
                val page = RemoteHostPage.parse(raw, request.after)
                state.update { it.finish(request, page) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                val label = error.message?.let { code -> remoteAccessMessage(code).takeUnless { it == code } }
                state.update { it.finish(request, error = label ?: "读取设备列表失败，请刷新重试") }
            } finally {
                state.update { it.finish(request) }
            }
        }
    }
}
