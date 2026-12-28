package org.netgo.client

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import org.netgo.runtime.Platform
import java.io.File
import org.json.JSONObject
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class VpnPlatform(private val service: NetGoVpnService) : Platform {
    private val folder = File(service.filesDir, "device-keys").apply { mkdirs() }
    private val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private val alias = "NetGo.DeviceKeyEncryption"
    @Volatile var systemDns: List<String> = emptyList()
    private fun key(): SecretKey = synchronized(store) {
        (store.getKey(alias, null) as? SecretKey) ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build()); generateKey()
        }
    }
    private fun file(scope: String): AtomicFile { require(scope.matches(Regex("[A-Za-z0-9][A-Za-z0-9_.-]{0,62}"))); return AtomicFile(File(folder, "$scope.gcm")) }
    override fun readKey(scope: String): ByteArray {
        val target = file(scope); if (!target.baseFile.exists()) return ByteArray(0)
        val bytes = target.readFully(); require(bytes.size in 28..65564)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding"); cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes.copyOfRange(0, 12)))
        return cipher.doFinal(bytes, 12, bytes.size - 12).also { require(it.size in 1..65536) }
    }
    override fun writeKey(scope: String, bytes: ByteArray) {
        require(bytes.size in 1..65536)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding"); cipher.init(Cipher.ENCRYPT_MODE, key())
        val target = file(scope); val output = target.startWrite()
        try { output.write(cipher.iv); output.write(cipher.doFinal(bytes)); target.finishWrite(output) }
        catch (error: Exception) { target.failWrite(output); throw error }
    }
    @Synchronized override fun configureNative(settings: ByteArray): Long {
        val config = JSONObject(settings.decodeToString())
        val builder = service.Builder().setSession("NetGo").setMtu(1280)
            .addAddress(config.getString("address"), config.getInt("prefix"))
        val routes = config.getJSONArray("routes")
        for (index in 0 until routes.length()) {
            val (address, prefix) = routes.getString(index).split('/', limit = 2)
            builder.addRoute(address, prefix.toInt())
        }
        val dns = config.optJSONArray("dns")
        if (dns == null || dns.length() == 0) systemDns.forEach { builder.addDnsServer(it) }
        else for (index in 0 until dns.length()) builder.addDnsServer(dns.getString(index))
        return builder.establish()?.use { it.detachFd().toLong() } ?: error("VPN 授权已失效")
    }

    override fun protectSocket(fd: Int): Boolean = service.protect(fd)
}
