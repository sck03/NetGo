package org.netgo.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.json.JSONObject

class RemoteHostPageTest {
    @Test fun historyAndFavoritesOnlyExposeCurrentGrants() {
        val status = JSONObject().put("site_id", "home")
        assertEquals(null, status.directoryAccess())
        val lease = JSONObject().put("user_id", "alpha").put("id", "lease-1")
        status.put("lease", lease)
        val first = checkNotNull(status.directoryAccess())
        assertEquals("home/alpha", first.account)
        lease.put("id", "lease-2")
        val renewed = checkNotNull(status.directoryAccess())
        assertTrue(first != renewed && first.account == renewed.account)
        lease.put("user_id", "beta")
        assertTrue(first.account != status.directoryAccess()?.account)
        val a = RemoteHost("a", "A", "busy", 3)
        val b = RemoteHost("b", "B", "ready", 1)
        val restricted = b.copy(capabilities = 0)
        assertFalse(restricted.ready)
        assertEquals("未获观看权限", restricted.availability)
        val hosts = listOf(a, b)
        val saved = setOf("gone", "a")
        val recent = listOf("b", "gone", "a")
        assertEquals(listOf(a), DeviceFilter.FAVORITES.rows(hosts, false, saved, recent))
        assertEquals(listOf(b, a), DeviceFilter.RECENT.rows(hosts, false, saved, recent))
        assertEquals(listOf(b), DeviceFilter.RECENT.rows(hosts, true, saved, recent))
        assertTrue(DeviceFilter.FAVORITES.rows(hosts, true, saved, recent).isEmpty())
    }

    @Test fun siteStatusExplainsRecoveryAndHidesInternalErrors() {
        assertEquals("已连接", siteStatus("connected", "old error"))
        assertTrue(siteStatus("recovering", "network_path_unavailable").contains("恢复站点网关"))
        assertTrue(siteStatus("failed", "session_conflict").contains("替换"))
        assertFalse(siteStatus("failed", "driver detail").contains("driver"))
        assertEquals("连接状态未知", siteStatus("future"))
    }

    @Test fun remoteActionsRequireActiveSelectedSite() {
        val status = JSONObject().put("state", "connected").put("site_id", "alpha").put("remote_active", true).put("remote_ready", true)
        assertTrue(status.remoteReadyFor("alpha"))
        assertFalse(status.remoteActiveFor("beta"))
        assertFalse(status.remoteReadyFor(""))
        status.put("state", "negotiating")
        assertFalse(status.remoteReadyFor("alpha"))
        status.put("state", "degraded")
        assertTrue(status.remoteReadyFor("alpha"))
        status.put("state", "recovering").put("remote_ready", false)
        assertTrue(status.remoteActiveFor("alpha")) // recovering: keep the existing session only
        assertFalse(status.remoteReadyFor("alpha"))
        status.put("state", "connected").put("remote_ready", true).put("remote_active", "true")
        assertFalse(status.remoteReadyFor("alpha"))
    }

    @Test fun rustConnectionStateContract() {
        val states = JSONObject(checkNotNull(javaClass.getResourceAsStream("/connection.json"))
            .bufferedReader().use { it.readText() }).getJSONArray("states")
        for (i in 0 until states.length()) {
            val state = states.getJSONObject(i)
            val status = JSONObject().put("state", state.getString("state")).put("site_id", "site")
                .put("remote_active", true).put("remote_ready", true)
            assertEquals(state.getBoolean("active"), status.remoteActiveFor("site"))
            assertEquals(state.getBoolean("ready"), status.remoteReadyFor("site"))
        }
    }

    @Test fun transferProgressUsesTaskIdentityAndNullableEta() {
        val queue = TransferQueue()
        val event = JSONObject().put("action", "download").put("transfer_id", 1).put("name", "file")
            .put("queued", true).put("bytes", 0).put("size", 0).put("bytes_per_second", 0)
            .put("eta_seconds", JSONObject.NULL)
        queue.receive(event)
        assertEquals(null, queue.rows.single().progress.etaSeconds)
        queue.receive(event.put("queued", false).put("size", 122880).put("bytes", 81920)
            .put("bytes_per_second", 40960).put("eta_seconds", 1))
        assertEquals(1L, queue.rows.single().progress.etaSeconds)
        queue.receive(event.put("done", true))
        queue.receive(event.put("done", false).put("transfer_id", 2))
        queue.drain()
        assertEquals(2, queue.rows.size)
        assertTrue(queue.rows.all { it.done })
        assertEquals("remote_transfer_cancelled", queue.rows.first().error)
        assertEquals("", queue.rows.last().error)
    }

    @Test fun remoteStatusContract() {
        val messages = JSONObject(checkNotNull(javaClass.getResourceAsStream("/i18n/remote-status.json"))
            .bufferedReader().use { it.readText() })
        assertTrue(messages.length() > 0)
        for (code in messages.keys()) assertEquals(code, messages.getString(code), remoteAccessMessage(code))
        assertEquals("future_code", remoteAccessMessage("future_code"))
    }

    @Test fun nativeInventoryContract() {
        val raw = checkNotNull(javaClass.getResourceAsStream("/remote-inventory.json"))
            .bufferedReader().use { it.readText() }
        val page = RemoteHostPage.parse(raw, "a")
        assertEquals("f", page.after)
        val items = page.merged()
        assertEquals(listOf("b", "c", "d", "f"), items.map { it.id })
        val (ready, busy, limited, offline) = items
        assertEquals("长期有效", ready.expiryLabel)
        assertEquals(1L, ready.grantRevision)
        assertTrue(busy.expiryLabel.endsWith("到期"))
        assertTrue(!offline.ready && offline.label.contains("VPN 未连接"))
        assertTrue(ready.ready && ready.label.contains("需本机确认"))
        assertTrue(!busy.ready && busy.label.contains("授权免确认"))
        assertTrue(!limited.ready && limited.label.contains("已达上限"))
        assertThrows(IllegalStateException::class.java) { RemoteHostPage.parse(raw, page.after) }
    }

    @Test fun unknownConsentNeverAdvertisesUnattendedAccess() {
        val raw = """{"next_after":"","hosts":[
            {"id":"a","name":"A","capabilities":1,"require_consent":0},
            {"id":"b","name":"B","capabilities":1,"require_consent":"false"},
            {"id":"c","name":"C","capabilities":1}
        ]}"""
        val items = RemoteHostPage.parse(raw, "").merged()
        assertEquals(3, items.size)
        for (item in items) {
            assertFalse(item.ready)
            assertTrue(item.requireConsent == null && item.label.contains("确认方式未知"))
        }
    }

    @Test fun gatewayRoutingAndResourcePortsAreExplicit() {
        val fallback = PeerHealth("id", "10.0.0.2", false, "gateway", null, null, 23, false)
        assertEquals("经站点网关", fallback.pathLabel())
        assertEquals("直连 · 23 ms", fallback.copy(reachable = true, path = "direct").pathLabel())
        val target = JSONObject("""{"protocol":"tcp","cidr":"10.0.0.0/24","ports":[22,443]}""")
        assertEquals("10.0.0.0/24 · TCP · 22, 443", target.resourceTarget(false))
    }

    @Test fun searchUsesEscapedTargetsAndDiscardsPreviousPages() {
        assertEquals("/netgo/v4/remote?after=cursor-1&q=%E7%94%B2+%26%2B%25", RemoteHostPage.path("cursor-1", " 甲 &+% "))
        assertEquals("/netgo/v4/remote", RemoteHostPage.path("", "   "))
        RemoteHostPage.path("", "🏠".repeat(64))
        for (invalid in listOf("🏠".repeat(65), "x\ny", "a\uD800")) {
            assertThrows(IllegalStateException::class.java) { RemoteHostPage.path("", invalid) }
        }
        val first = RemoteHostInventory().begin(false)!!
        val changed = first.begin(false, "office")!!
        val page = RemoteHostPage.parse("""{"hosts":[{"id":"a","capabilities":1}],"next_after":"b"}""", "")
        assertTrue(changed.finish(first.pending!!, page) === changed)
        val more = changed.finish(changed.pending!!, page).begin(true)!!
        assertEquals("office", more.pending!!.search)
        assertEquals("b", more.pending.after)
        assertTrue(more.begin(false, "home")!!.hosts.isEmpty())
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
        assertEquals("f", query.after)
        val updates = RemoteHostPage.parse("""{"next_after":"","hosts":[
            {"id":"b","capabilities":1,"status":"busy","require_consent":false},
            {"id":"c","capabilities":2},
            {"id":"f","capabilities":1},
            {"id":"f","capabilities":1,"status":"ready"}
        ]}""", query.after)
        val merged = more.finish(query, updates)
        assertFalse(merged.loading || merged.hasMore)
        assertEquals(listOf("b", "d", "f"), merged.hosts.map { it.id })
        assertTrue(!merged.hosts.first().ready && merged.hosts.first().requireConsent == false && merged.hosts.last().ready)
        val refresh = merged.begin(false)!!
        assertEquals(initial, refresh.finish(refresh.pending!!, first))
    }

    @Test fun rejectMalformedOrOversizedPages() {
        val minimal = """{"hosts":[{"id":"b","capabilities":1}],"next_after":""}"""
        val host = RemoteHostPage.parse(minimal, "").merged().single()
        assertTrue(!host.ready && host.label.startsWith("b · 状态未知"))
        assertThrows(IllegalStateException::class.java) { RemoteHostPage.parse(minimal, "?") }
        val rows = List(51) { """{"id":"b","capabilities":0}""" }.joinToString(",")
        for (raw in listOf("{", """{"hosts":[],"next_after":"g\n"}""",
                """{"hosts":[{"id":"b","capabilities":1.0}],"next_after":""}""",
                """{"hosts":[{"id":"b","capabilities":true}],"next_after":""}""",
                """{"hosts":[{"id":"b","capabilities":1,"status":"ready","connect_error":null}],"next_after":""}""",
                """{"hosts":[{"id":"b","capabilities":1,"name":42}],"next_after":""}""",
                """{"hosts":[$rows],"next_after":""}""")) {
            val error = assertThrows(IllegalStateException::class.java) { RemoteHostPage.parse(raw, "f") }
            assertEquals("remote_invalid_page", error.message)
        }
    }
}
