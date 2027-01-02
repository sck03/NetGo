import Foundation

@main
struct ClientStateTests {
    static func snapshot(remote: Bool) throws -> SiteSnapshot {
        let data = """
        {
          "state":"connected","site_id":"home","user_name":"Test","control_candidate":"lan","error":"",
          "internet":false,"remote_active":\(remote),"remote_ready":\(remote),
          "lease":{"id":"a","user_id":"u","expires_at":"2027-01-01T00:00:00Z","resources":[
            {"name":"web","protocol":"tcp","cidr":"10.2.0.1/32","ports":[80,443]},
            {"name":"wan","protocol":"internet","cidr":"0.0.0.0/0","ports":[]}
          ]},
          "data":{"ip":"10.1.1.2","rx":11,"tx":12,"total_rx":600,"total_tx":700,"stats_stale":false,
            "peers":[{"id":"b","ip":"10.1.1.3","gateway":false,"path":"gateway","reachable":false}]}
        }
        """
        return try JSONDecoder().decode(SiteSnapshot.self, from: Data(data.utf8))
    }

    @MainActor static func main() async throws {
        precondition(siteDate("2027-01-01T00:00:00.125Z") != nil)
        let status = try snapshot(remote: false)
        precondition(status.ready && !status.canBrowse && status.data.rx == 11)
        precondition(status.data.peers[0].pathLabel == "经网关")
        precondition(status.resources[0].contains("TCP 80, 443"))
        precondition(status.resources[1].contains("未启用"))
        let ready = try snapshot(remote: true)
        precondition(ready.canBrowse)

        let suite = "netgo.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        let directory = HostDirectory(defaults: defaults)
        let access = HostDirectory.Access(site: "home", user: "u", lease: "a")
        let load: RemoteRequest = { request, active in
            precondition(request["operation"] as? String == "remote_inventory")
            let query = request["search"] as! String
            precondition(query != "stale")
            let more = request["after"] as? String == "b"
            let id = query == "new" ? "c" : "b"
            let page = """
            {"hosts":[{"id":"\(id)","status":"ready","capabilities":\(more ? 1 : 3),"grant_revision":\(more ? 2 : 1)}],
             "next_after":"\(more ? "" : "b")"}
            """
            return Data(page.utf8)
        }
        @MainActor func waitForPage() async throws {
            for _ in 0..<150 where directory.loading { try await Task.sleep(for: .milliseconds(10)) }
            precondition(!directory.loading && directory.error.isEmpty)
        }
        directory.activate(access, request: load)
        precondition(!directory.loading)
        directory.setVisible(true)
        try await waitForPage()
        let host = directory.rows[0]
        directory.select(host)
        precondition(directory.permissions == ClientContract.defaultPermissions & UInt32(host.capabilities))
        directory.permissions = ClientContract.view
        directory.select(host)
        precondition(directory.permissions == ClientContract.view && directory.readyCount == 1)
        directory.load(more: true)
        try await waitForPage()
        precondition(directory.selection == nil && directory.permissions == ClientContract.defaultPermissions)
        let granted = directory.rows[0]
        directory.toggleFavorite(granted)
        directory.visited(granted.id)
        directory.filter = .favorites
        precondition(directory.rows == [granted])
        directory.filter = .recent
        precondition(directory.rows == [granted])
        directory.filter = .all
        directory.searchFor("stale")
        directory.searchFor("new")
        try await waitForPage()
        precondition(directory.rows.map(\.id) == ["c"])
        directory.activate(.init(site: "home", user: "other", lease: "b"), request: load)
        try await waitForPage()
        precondition(directory.favorites.isEmpty && directory.search.isEmpty)
        directory.filter = .recent
        precondition(directory.rows.isEmpty)
        directory.setVisible(false)
        directory.activate(access, request: load)
        precondition(!directory.loading && directory.favorites == ["b"])
        directory.activate(nil)
        precondition(directory.count == 0 && directory.rows.isEmpty)
    }
}
