package org.netgo.client

import java.lang.reflect.Modifier
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class NativeIdentityAbiTest {
    @Test fun identityInitializerHasTheExactJniNameAndSignature() {
        // Metadata lookup does not initialize the companion or load the library.
        // Kotlin internal methods acquire a module suffix and break JNI lookup.
        val companion = Class.forName("org.netgo.client.NativeRemote\$Companion", false, javaClass.classLoader)
        val method = companion.getDeclaredMethod("initializeIdentityNative", ByteArray::class.java)
        assertTrue(Modifier.isNative(method.modifiers))
        assertEquals(java.lang.Boolean.TYPE, method.returnType)
    }

    @Test fun controlPassesUtf8BodyAndCleanupDeadlineThroughJni() {
        val viewer = Class.forName("org.netgo.client.NativeRemote", false, javaClass.classLoader)
        val method = viewer.getDeclaredMethod("control", String::class.java, String::class.java,
            ByteArray::class.java, String::class.java, Integer.TYPE)
        assertEquals(ByteArray::class.java, method.returnType)
    }

    @Test fun formatIncludesNegotiatedCodec() {
        val viewer = Class.forName("org.netgo.client.NativeRemote", false, javaClass.classLoader)
        val format = viewer.getDeclaredMethod("onFormat", *Array(5) { Integer.TYPE })
        assertEquals(java.lang.Boolean.TYPE, format.returnType)
        assertEquals(java.lang.Boolean.TYPE, viewer.getDeclaredMethod("supportsAv1").returnType)
    }
}
