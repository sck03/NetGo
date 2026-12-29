package org.netgo.client

import android.content.Context
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal enum class DeviceFilter(val label: String) {
    ALL("全部"), FAVORITES("收藏"), RECENT("最近");

    fun rows(loaded: List<RemoteHost>, readyOnly: Boolean, favorites: Set<String>, recent: List<String>): List<RemoteHost> {
        val hosts = if (readyOnly) loaded.filter { it.ready } else loaded
        return when (this) {
            ALL -> hosts.sortedByDescending { it.ready }
            FAVORITES -> hosts.filter { it.id in favorites }.sortedByDescending { it.ready }
            RECENT -> {
                val byId = hosts.associateBy { it.id }
                recent.mapNotNull { byId[it] }
            }
        }
    }
}

// Keep only opaque IDs. Never persist names, invitations, search terms or granted permissions.
internal class Favorites(private val context: Context, private val account: String) {
    private val prefs by lazy { context.getSharedPreferences("favorites", Context.MODE_PRIVATE) }
    var ids by mutableStateOf<Set<String>?>(null)
        private set

    suspend fun load() {
        ids = withContext(Dispatchers.IO) { prefs.getStringSet(account, null).orEmpty().toSet() }
    }

    fun toggle(id: String) {
        val old = ids ?: return
        val next = if (id in old) old - id else old + id
        ids = next
        prefs.edit().putStringSet(account, next).apply()
    }
}

@Composable internal fun rememberFavorites(account: String): Favorites {
    val context = LocalContext.current.applicationContext
    val favorites = remember(account) { Favorites(context, account) }
    LaunchedEffect(favorites) { favorites.load() }
    return favorites
}
