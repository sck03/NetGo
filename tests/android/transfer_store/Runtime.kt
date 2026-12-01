package org.netgo.client
import kotlinx.coroutines.flow.MutableStateFlow
object NetGoRuntime { val message = MutableStateFlow("") }
object NativeRemote {
 fun fileNameValidNative(bytes: ByteArray): Boolean {
  val text = bytes.toString(Charsets.UTF_8)
  return text.isNotEmpty() && bytes.size <= 180 && !text.startsWith('.') && !text.contains('/') && !text.contains('\\')
 }
}
