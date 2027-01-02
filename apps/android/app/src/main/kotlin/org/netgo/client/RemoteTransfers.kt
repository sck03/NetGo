package org.netgo.client

import android.content.Context
import android.net.Uri
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

// Main dispatcher, one instance per viewer. Preparation owns the file until
// submit accepts it. Only a matching completion or worker drain can free it then.
internal class RemoteTransfers(
    private val context: Context,
    private val scope: CoroutineScope,
    private val viewerMessage: MutableStateFlow<String>,
    private val submit: (String, File, String) -> Boolean
) {
    private val downloads = RemoteDownloads.shared(context)
    private var selecting = false
    private var capabilities = 0
    private val upload = Slot("upload") { file, _ -> file.delete() }
    private val download = Slot("download", downloads::finish)
    val uploadPending = upload.pending.asStateFlow()
    val downloadPending = download.pending.asStateFlow()

    private inner class Slot(val action: String, val release: (File, Boolean) -> Unit) {
        val pending = MutableStateFlow(false)
        private var job: Job? = null
        private var owned: File? = null

        fun prepare(stage: suspend ((File, String) -> Boolean) -> Unit) {
            if (pending.value || !scope.isActive) return
            pending.value = true
            job = scope.launch(start = CoroutineStart.UNDISPATCHED) {
                try {
                    stage { file, name ->
                        val accepted = isActive && submit(action, file, name)
                        if (accepted) owned = file
                        accepted
                    }
                } catch (cancelled: CancellationException) { throw cancelled }
                catch (_: InvalidRemoteFileName) {
                    if (isActive) viewerMessage.value = "文件名不受支持，请缩短或重命名后重试；不能以点开头或包含特殊字符"
                } catch (error: Exception) {
                    if (isActive) viewerMessage.value = if (action == "download")
                        error.message ?: "无法准备下载文件" else "无法读取文件，单文件上限 1 GiB"
                } finally { pending.value = owned != null }
            }
        }

        fun cancel() { job?.cancel() }

        fun finish(success: Boolean, path: String? = null) {
            val file = owned ?: return
            if (path != null && path != file.absolutePath) return
            owned = null
            pending.value = false
            release(file, success)
        }
    }

    fun permissions(bits: Int) {
        capabilities = bits
        if (bits and ClientContract.upload == 0) { selecting = false; upload.cancel() }
        if (bits and ClientContract.download == 0) download.cancel()
    }

    fun selectUpload(launch: () -> Unit) {
        if (selecting || upload.pending.value || capabilities and ClientContract.upload == 0) return
        selecting = true
        try { launch() } catch (error: Exception) { selecting = false; throw error }
    }

    fun uploadSelected(uri: Uri?) {
        if (!selecting) return
        selecting = false
        // The picker may return after timeout, permission revocation or teardown.
        if (!scope.isActive || capabilities and ClientContract.upload == 0) return
        if (uri != null) upload.prepare { accept -> stageRemoteUpload(context, uri, accept) }
    }

    fun download(name: String) {
        if (capabilities and ClientContract.download == 0) return
        download.prepare { accept -> downloads.prepare(name) { accept(it, name) } }
    }

    fun cancelPreparation() {
        selecting = false
        upload.cancel()
        download.cancel()
    }

    fun complete(action: String, path: String, success: Boolean) {
        when (action) {
            "upload" -> upload.finish(success, path)
            "download" -> download.finish(success, path)
        }
    }

    fun drained() {
        permissions(0)
        upload.finish(false)
        download.finish(false)
    }
}
