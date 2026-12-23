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
 testHandoff(context, scope, dispatcher)
 scope.cancel()
 println("PASS transfer persistence, orphan recovery, export retry, quota, rejection, cancellation and native ownership")
}

private suspend fun testHandoff(context: Context, scope: CoroutineScope, dispatcher: QueuedDispatcher) {
 val source = File(context.base, "source.txt").apply { writeText("staged") }
 val uri = Uri(source.absolutePath)
 val staged = File(context.cacheDir, "remote-upload")
 val root = File(context.noBackupFilesDir, "remote-downloads")
 val submissions = mutableListOf<File>()
 var accept = false
 val transfers = RemoteTransfers(context, scope) { _, file, _ -> submissions.add(file); accept }
 suspend fun resume() = withTimeout(3000) {
  until { dispatcher.tasks.isNotEmpty() }
  dispatcher.tick()
 }
 fun upload() { transfers.selectUpload {}; transfers.uploadSelected(uri) }
 transfers.selectUpload { error("view-only upload") }
 transfers.permissions(48)
 transfers.selectUpload {}
 transfers.cancelPreparation()
 transfers.uploadSelected(uri)
 check(!transfers.uploadPending.value)
 upload()
 // Hold the main dispatcher until staging has returned from IO.
 until { dispatcher.tasks.isNotEmpty() }
 transfers.cancelPreparation()
 resume()
 check(!transfers.uploadPending.value && staged.listFiles().orEmpty().isEmpty())
 transfers.download("cancel.txt")
 until { dispatcher.tasks.isNotEmpty() }
 transfers.permissions(16)
 transfers.permissions(48)
 resume()
 until { root.listFiles().orEmpty().isEmpty() }
 check(!transfers.downloadPending.value && submissions.isEmpty())
 upload(); resume()
 check(!submissions.single().exists() && !transfers.uploadPending.value)
 accept = true
 upload(); resume()
 val live = submissions.last()
 check(live.readText() == "staged")
 transfers.cancelPreparation()
 transfers.complete("upload", submissions.first().absolutePath, false)
 check(live.isFile && transfers.uploadPending.value)
 transfers.complete("upload", live.absolutePath, true)
 check(!live.exists() && !transfers.uploadPending.value)
 transfers.download("drain.txt"); resume()
 upload(); resume()
 transfers.drained()
 until { root.listFiles().orEmpty().isEmpty() }
 check(!transfers.downloadPending.value && !transfers.uploadPending.value && !submissions.last().exists())
}
