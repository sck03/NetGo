package org.netgo.client
import android.content.Context
import android.net.Uri
import java.io.File
import java.util.UUID
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.*

private suspend fun until(condition: () -> Boolean) = withTimeout(3000) { while(!condition()) delay(5) }
private fun reopen(context: Context): RemoteDownloads = RemoteDownloads::class.java.getDeclaredConstructor(Context::class.java)
 .apply { isAccessible = true }.newInstance(context)
private class QueuedDispatcher: CoroutineDispatcher() {
 val tasks = LinkedBlockingQueue<Runnable>()
 override fun dispatch(context: CoroutineContext, block: Runnable) { tasks.add(block) }
 fun tick() { tasks.poll(100,TimeUnit.MILLISECONDS)?.run() }
}
fun main(args: Array<String>) = runBlocking {
 val context = Context(File(args.single()).apply { mkdirs() })
 val staleUpload = File(context.cacheDir,"remote-upload/stale.bin").apply { parentFile.mkdirs(); writeText("orphan") }
 val store = RemoteDownloads.shared(context)
 store.ready()
 check(!staleUpload.exists())
 var completed: File? = null
 store.prepare("result.txt") { file -> file.writeText("retained download"); completed=file; true }
 store.finish(completed!!,true)
 val completedFile = checkNotNull(completed)
 until { store.items.value.size == 1 }
 // No viewer owns this store. Recreating it models a new process reading disk.
 val pending = File(context.noBackupFilesDir,"remote-downloads/${UUID.randomUUID()}").apply { mkdirs() }
 File(pending,".pending").writeText(""); File(pending,"partial.bin").writeText("unfinished")
 val recovered = reopen(context)
 recovered.ready()
 check(recovered.items.value.single().file.readText() == "retained download" && !pending.exists())
 context.contentResolver.fail=true
 recovered.export(completedFile,Uri(File(context.base,"export.txt").path))
 until { !recovered.busy.value }
 check(completedFile.isFile && recovered.items.value.size == 1)
 context.contentResolver.fail=false
 recovered.export(completedFile,Uri(File(context.base,"export.txt").path))
 until { !recovered.busy.value }
 check(recovered.items.value.isEmpty() && File(context.base,"export.txt").readText() == "retained download")
 val reservations=mutableListOf<File>()
 repeat(4) { recovered.prepare("reserve.txt") { reservations.add(it); true } }
 check(runCatching { recovered.prepare("overflow.txt") { true } }.isFailure)
 reservations.forEach { recovered.finish(it,false) }
 val root=File(context.noBackupFilesDir,"remote-downloads")
 until { root.listFiles().orEmpty().isEmpty() }
 recovered.prepare("rejected.txt") { false }
 until { root.listFiles().orEmpty().isEmpty() }
 val dispatcher=QueuedDispatcher()
 val scope=CoroutineScope(SupervisorJob()+dispatcher)
 val job=scope.launch { recovered.prepare("cancelled.txt") { error("cancelled preparation transferred ownership") } }
 dispatcher.tick()
 until { root.listFiles().orEmpty().isNotEmpty() }
 job.cancel()
 while(!job.isCompleted) dispatcher.tick()
 until { root.listFiles().orEmpty().isEmpty() }
 scope.cancel()
 println("PASS download persistence, orphan recovery, export retry, quota, rejection and cancellation ownership")
}
