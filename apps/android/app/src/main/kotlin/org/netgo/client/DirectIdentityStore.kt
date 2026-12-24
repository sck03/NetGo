package org.netgo.client

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import kotlinx.coroutines.flow.MutableStateFlow
import java.io.File
import java.io.FileNotFoundException
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

// Device-only encrypted storage, separate from site accounts and cloud backup.
internal object DirectIdentityStore {
    private const val alias = "org.netgo.direct.identity.v1"
    val ready = MutableStateFlow(false)
    val loading = MutableStateFlow(false)
    val status = MutableStateFlow("正在读取本机设备身份")

    @Synchronized fun initialize(context: Context) {
        if (ready.value) return
        loading.value = true
        status.value = "正在读取本机设备身份"
        var seed: ByteArray? = null
        try {
            val store = AtomicFile(File(context.noBackupFilesDir, "direct-identity.aead"))
            val encrypted = try {
                store.openRead().use { input ->
                    val buffer = ByteArray(62)
                    var size = 0
                    while (size < buffer.size) {
                        val count = input.read(buffer, size, buffer.size - size)
                        if (count < 0) break
                        if (count == 0) continue
                        size += count
                    }
                    val bytes = buffer.copyOf(size)
                    require(bytes.size == 61 && bytes[0] == 1.toByte()) { "设备身份存储损坏" }
                    bytes
                }
            } catch (error: FileNotFoundException) {
                if (store.baseFile.exists() || File(store.baseFile.path + ".bak").exists()) throw error
                null
            }
            val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val key = if (keyStore.containsAlias(alias)) {
                keyStore.getKey(alias, null) as SecretKey
            } else {
                check(encrypted == null) { "设备身份的系统密钥不可用" }
                KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
                    init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setRandomizedEncryptionRequired(true).build())
                }.generateKey()
            }
            seed = if (encrypted != null) {
                Cipher.getInstance("AES/GCM/NoPadding").apply {
                    init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, encrypted.copyOfRange(1, 13)))
                    updateAAD(alias.toByteArray(Charsets.UTF_8))
                }.doFinal(encrypted, 13, encrypted.size - 13)
            } else {
                val generated = ByteArray(32).also { SecureRandom().nextBytes(it) }
                try {
                    val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply {
                        init(Cipher.ENCRYPT_MODE, key)
                        updateAAD(alias.toByteArray(Charsets.UTF_8))
                    }
                    check(cipher.iv.size == 12)
                    val bytes = byteArrayOf(1) + cipher.iv + cipher.doFinal(generated)
                    val output = store.startWrite()
                    try { output.write(bytes); store.finishWrite(output) }
                    catch (error: Exception) { store.failWrite(output); throw error }
                    generated
                } catch (error: Exception) { generated.fill(0); throw error }
            }
            require(seed.size == 32) { "设备身份长度无效" }
            check(NativeRemote.initializeIdentityNative(seed)) { "本机设备身份无法初始化" }
            ready.value = true
            status.value = "设备身份已保存，重启后设备码保持不变"
        } catch (_: Exception) {
            ready.value = false
            status.value = "设备身份存储不可用，直连已禁用。请解锁设备并检查应用存储后重试；身份不会自动重置。"
        } finally { seed?.fill(0); loading.value = false }
    }
}
