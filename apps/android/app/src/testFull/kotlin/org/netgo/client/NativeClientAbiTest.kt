package org.netgo.client

import java.lang.reflect.Modifier
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.netgo.runtime.Client
import org.netgo.runtime.Platform
import org.netgo.runtime.RemoteActivity

class NativeClientAbiTest {
    @Test fun clientResponsesAndTunnelSettingsUseUtf8Bytes() {
        // Class literals inspect signatures without loading the Android library on the JVM.
        val execute = Client::class.java.getDeclaredMethod(
            "executeNative", java.lang.Long.TYPE, ByteArray::class.java, RemoteActivity::class.java
        )
        assertTrue(Modifier.isNative(execute.modifiers))
        assertEquals(ByteArray::class.java, execute.returnType)
        val configure = Platform::class.java.getDeclaredMethod("configureNative", ByteArray::class.java)
        assertEquals(java.lang.Long.TYPE, configure.returnType)
    }
}
