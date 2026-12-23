package android.content
import android.net.Uri
import java.io.File
import java.io.OutputStream
class Context(val base: File) {
 val applicationContext: Context get() = this
 val noBackupFilesDir = File(base, "files").apply { mkdirs() }
 val cacheDir = File(base, "cache").apply { mkdirs() }
 val contentResolver = ContentResolver()
}
class ContentResolver {
 var fail = false
 fun openInputStream(uri: Uri): java.io.InputStream? = File(uri.path).inputStream()
 fun query(uri: Uri, columns: Array<String>, selection: String?, args: Array<String>?, order: String?): NameCursor? = NameCursor(File(uri.path).name)
 fun openOutputStream(uri: Uri, mode: String): OutputStream? {
  if(fail) throw java.io.IOException("provider unavailable")
  return File(uri.path).outputStream()
 }
}
class NameCursor(private val name: String) : AutoCloseable {
 fun moveToFirst() = true
 fun getString(index: Int) = name
 override fun close() {}
}
