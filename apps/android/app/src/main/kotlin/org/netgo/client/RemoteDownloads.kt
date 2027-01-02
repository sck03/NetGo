package org.netgo.client

import android.content.Context
import android.net.Uri
import java.io.File
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.SimpleFileVisitor
import java.nio.file.FileVisitResult
import java.nio.file.attribute.BasicFileAttributes
import java.util.UUID
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal data class RemoteDownload(val file: File, val bytes: Long)

// Application-owned completed downloads survive both viewer teardown and process
// death. All directory IO is serialized off the main thread. Pending markers
// separate unfinished native transfers from files the UI may export or delete.
internal class RemoteDownloads private constructor(context: Context) {
    private val context = context.applicationContext
    private val root = File(context.noBackupFilesDir, "remote-downloads")
    private val mutex = Mutex()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val reserved = mutableSetOf<File>()
    private val entries = MutableStateFlow<List<RemoteDownload>>(emptyList())
    val items = entries.asStateFlow()
    private val message = MutableStateFlow("")
    val notice = message.asStateFlow()
    private val working = MutableStateFlow(false)
    val busy = working.asStateFlow()
    private val initialized = scope.async {
        mutex.withLock {
            check(root.isDirectory || root.mkdirs())
            // Startup runs once, before any staging/native writer can begin.
            removeTree(File(context.cacheDir, "remote-download"))
            removeTree(File(context.cacheDir, "remote-upload"))
            root.listFiles()?.filter { owned(it) && File(it, ".pending").exists() }
                ?.forEach { removeTree(it) }
            refresh()
        }
    }

    init {
        initialized.invokeOnCompletion { error ->
            if (error != null) message.value = "无法读取下载记录，请检查应用存储空间"
        }
    }

    // walkFileTree does not follow links. Only this application's dedicated
    // transfer directories or a direct UUID child may be removed.
    private fun removeTree(folder: File) {
        check(folder == File(context.cacheDir, "remote-download") ||
            folder == File(context.cacheDir, "remote-upload") || folder.parentFile == root)
        if (!Files.exists(folder.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS)) return
        Files.walkFileTree(folder.toPath(), object : SimpleFileVisitor<Path>() {
            override fun visitFile(file: Path, attrs: BasicFileAttributes): FileVisitResult {
                Files.delete(file)
                return FileVisitResult.CONTINUE
            }
            override fun postVisitDirectory(dir: Path, error: java.io.IOException?): FileVisitResult {
                if (error != null) throw error
                Files.delete(dir)
                return FileVisitResult.CONTINUE
            }
        })
    }

    suspend fun ready() { initialized.await() }
    private fun owned(folder: File) = folder.isDirectory && !Files.isSymbolicLink(folder.toPath()) &&
        runCatching { UUID.fromString(folder.name).toString() == folder.name && folder.canonicalFile.parentFile == root.canonicalFile }.getOrDefault(false)

    private fun refresh() {
        entries.value = root.listFiles().orEmpty().filter { owned(it) && !File(it, ".pending").exists() }
            .flatMap { folder -> folder.listFiles().orEmpty().filter { it.isFile && !Files.isSymbolicLink(it.toPath()) && !it.name.startsWith('.') && it.canonicalFile.parentFile == folder.canonicalFile } }
            .sortedByDescending { it.lastModified() }.map { RemoteDownload(it, it.length()) }
    }

    suspend fun prepare(name: String, accept: (File) -> Boolean) {
        var file: File? = null
        var handedOff = false
        try {
            withContext(Dispatchers.IO) {
                ready()
                mutex.withLock {
                    require(NativeRemote.fileNameValidNative(name.toByteArray(Charsets.UTF_8)))
                    // Reserve the protocol's worst-case single-file size before writing.
                    check(entries.value.size + reserved.size < 128 &&
                        entries.value.sumOf { it.bytes } + (reserved.size + 1L) * (1L shl 30) <= (4L shl 30)) {
                        "请先导出或删除已有文件（最多 4 GiB / 128 项，新下载需预留 1 GiB）"
                    }
                    val folder = File(root, UUID.randomUUID().toString())
                    check(folder.mkdir())
                    try {
                        check(File(folder, ".pending").createNewFile())
                        file = File(folder, name).also { reserved.add(it) }
                    } catch (error: Exception) { removeTree(folder); throw error }
                }
            }
            currentCoroutineContext().ensureActive()
            handedOff = accept(checkNotNull(file))
        } finally {
            if (!handedOff) file?.let { finish(it, false) }
        }
    }

    fun finish(file: File, success: Boolean) {
        scope.launch {
            try {
                ready()
                mutex.withLock {
                    if (!reserved.remove(file)) return@withLock
                    if (success && file.isFile) check(File(file.parentFile, ".pending").delete())
                    else file.parentFile?.let { removeTree(it) }
                    refresh()
                }
            } catch (_: Exception) { message.value = "无法保存下载记录，请检查存储空间" }
        }
    }

    fun export(file: File, uri: Uri) = operate(file) {
        context.contentResolver.openOutputStream(uri, "w")!!.use { output ->
            file.inputStream().use { it.copyTo(output, 32768) }
        }
        removeTree(file.parentFile!!)
        "文件已导出"
    }

    fun discard(file: File) = operate(file) {
        removeTree(file.parentFile!!)
        "下载文件已删除"
    }

    private fun operate(file: File, action: () -> String) {
        if (!working.compareAndSet(false, true)) return
        scope.launch {
            try {
                ready()
                mutex.withLock {
                    check(entries.value.any { it.file == file } && owned(file.parentFile!!))
                    message.value = action()
                    refresh()
                }
            } catch (_: Exception) { message.value = "文件操作失败，原文件保留时可重试" }
            finally { working.value = false }
        }
    }

    companion object {
        private var instance: RemoteDownloads? = null
        @Synchronized fun shared(context: Context): RemoteDownloads =
            instance ?: RemoteDownloads(context).also { instance = it }
    }
}
