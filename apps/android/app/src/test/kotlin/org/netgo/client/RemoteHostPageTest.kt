package org.netgo.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteHostPageTest {
    @Test fun nativeInventoryContract() {
        val raw = checkNotNull(javaClass.getResourceAsStream("/remote-inventory.json"))
            .bufferedReader().use { it.readText() }
        val page = RemoteHostPage.parse(raw, "a")
        assertEquals("e", page.after)
        assertEquals(listOf("b", "c", "d"), page.hosts.map { it.id })
        val (ready, busy, limited) = page.hosts
        assertTrue(ready.ready && ready.label.contains("需本机确认"))
        assertTrue(!busy.ready && busy.label.contains("授权免确认"))
        assertTrue(!limited.ready && limited.label.contains("已达上限"))
        assertThrows(IllegalStateException::class.java) { RemoteHostPage.parse(raw, page.after) }
    }

    @Test fun unknownConsentNeverAdvertisesUnattendedAccess() {
        val raw = """{"next_after":"","hosts":[
            {"id":"a","name":"A","available_capabilities":1,"require_consent":0},
            {"id":"b","name":"B","available_capabilities":1,"require_consent":"false"},
            {"id":"c","name":"C","available_capabilities":1}
        ]}"""
        val items = RemoteHostPage.parse(raw, "").hosts
        assertEquals(3, items.size)
        for (item in items) {
            assertFalse(item.ready)
            assertTrue(item.requireConsent == null && item.label.contains("确认方式未知"))
        }
    }
}
