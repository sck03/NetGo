package org.netgo.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.json.JSONObject

class RemoteHostPageTest {
    @Test fun siteStatusExplainsRecoveryAndHidesInternalErrors() {
        assertEquals("已连接", siteStatus("connected", "old error"))
        assertTrue(siteStatus("recovering", "authentication_refresh_failed").contains("重试身份验证"))
        assertTrue(siteStatus("failed", "session_conflict").contains("替换"))
        assertFalse(siteStatus("failed", "driver detail").contains("driver"))
        assertEquals("连接状态未知", siteStatus("future"))
    }

    @Test fun remoteActionsRequireActiveSelectedSite() {
        val status = JSONObject().put("site_id", "alpha").put("remote_active", true).put("remote_ready", true)
        assertTrue(status.remoteReadyFor("alpha"))
        assertFalse(status.remoteActiveFor("beta"))
        assertFalse(status.remoteReadyFor(""))
        status.put("remote_ready", false)
        assertTrue(status.remoteActiveFor("alpha")) // recovering: keep the existing session only
        assertFalse(status.remoteReadyFor("alpha"))
        status.put("remote_ready", true).put("remote_active", "true")
        assertFalse(status.remoteReadyFor("alpha"))
    }

    @Test fun remoteStatusContract() {
        val messages = JSONObject(checkNotNull(javaClass.getResourceAsStream("/remote-status.json"))
            .bufferedReader().use { it.readText() })
        assertTrue(messages.length() > 0)
        for (code in messages.keys()) assertEquals(code, messages.getString(code), remoteAccessMessage(code))
        assertEquals("future_code", remoteAccessMessage("future_code"))
    }

    @Test fun nativeInventoryContract() {
        val raw = checkNotNull(javaClass.getResourceAsStream("/remote-inventory.json"))
            .bufferedReader().use { it.readText() }
        val page = RemoteHostPage.parse(raw, "a")
        assertEquals("e", page.after)
        val items = page.merged()
        assertEquals(listOf("b", "c", "d"), items.map { it.id })
        val (ready, busy, limited) = items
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
        val items = RemoteHostPage.parse(raw, "").merged()
        assertEquals(3, items.size)
        for (item in items) {
            assertFalse(item.ready)
            assertTrue(item.requireConsent == null && item.label.contains("确认方式未知"))
        }
    }

    @Test fun mergeRevocationsAndRejectStaleCallbacks() {
        val raw = checkNotNull(javaClass.getResourceAsStream("/remote-inventory.json"))
            .bufferedReader().use { it.readText() }
        val first = RemoteHostPage.parse(raw, "")
        val empty = RemoteHostInventory()
        assertTrue(empty.begin(true) == null)
        val stale = empty.begin(false)!!.pending!!
        val loading = empty.begin(false)!!
        assertTrue(loading.finish(stale, first) === loading)
        val initial = loading.finish(loading.pending!!, first)
        val failed = initial.begin(false)!!
        assertEquals(initial, failed.finish(failed.pending!!))
        val more = initial.begin(true)!!
        assertTrue(more.begin(false) == null && more.finish(stale).loading)
        val query = more.pending!!
        assertEquals("e", query.after)
        val updates = RemoteHostPage.parse("""{"next_after":"","hosts":[
            {"id":"b","available_capabilities":1,"status":"busy","require_consent":false},
            {"id":"c","available_capabilities":2},
            {"id":"f","available_capabilities":1},
            {"id":"f","available_capabilities":1,"status":"ready"}
        ]}""", query.after)
        val merged = more.finish(query, updates)
        assertFalse(merged.loading || merged.hasMore)
        assertEquals(listOf("b", "d", "f"), merged.hosts.map { it.id })
        assertTrue(!merged.hosts.first().ready && merged.hosts.first().requireConsent == false && merged.hosts.last().ready)
        val refresh = merged.begin(false)!!
        assertEquals(initial, refresh.finish(refresh.pending!!, first))
    }

    @Test fun rejectMalformedOrOversizedPages() {
        val minimal = """{"hosts":[{"id":"b","available_capabilities":1}],"next_after":""}"""
        val host = RemoteHostPage.parse(minimal, "").merged().single()
        assertTrue(!host.ready && host.label.startsWith("b · 状态未知"))
        assertThrows(IllegalStateException::class.java) { RemoteHostPage.parse(minimal, "?") }
        val rows = List(51) { """{"id":"b","available_capabilities":0}""" }.joinToString(",")
        for (raw in listOf("{", """{"hosts":[],"next_after":"g\n"}""",
                """{"hosts":[{"id":"b","available_capabilities":1.0}],"next_after":""}""",
                """{"hosts":[{"id":"b","available_capabilities":true}],"next_after":""}""",
                """{"hosts":[{"id":"b","available_capabilities":1,"status":"ready","connect_error":null}],"next_after":""}""",
                """{"hosts":[{"id":"b","available_capabilities":1,"name":42}],"next_after":""}""",
                """{"hosts":[$rows],"next_after":""}""")) {
            val error = assertThrows(IllegalStateException::class.java) { RemoteHostPage.parse(raw, "f") }
            assertEquals("remote_invalid_page", error.message)
        }
    }
}
