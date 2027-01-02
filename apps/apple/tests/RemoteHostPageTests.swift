import Foundation

@main
struct RemoteHostPageTests {
    static func main() throws {
        let data = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2]))
        let messages = try JSONDecoder().decode([String: String].self, from: data)
        precondition(!messages.isEmpty && remoteAccessMessage("future_code") == "future_code")
        for (code, message) in messages { precondition(remoteAccessMessage(code) == message, code) }
        let contract = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
        let page = try RemoteHostPage.load(site: "test", lease: "current", after: "a", search: " 北 京+& ") { request in
            precondition(request["operation"] as? String == "remote_inventory")
            precondition(request["site"] as? String == "test" && request["lease"] as? String == "current")
            precondition(request["after"] as? String == "a" && request["search"] as? String == " 北 京+& ")
            return contract
        }
        var list = RemoteHostInventory()
        precondition(list.begin(more: true) == nil)
        let stale = list.begin(more: false)!
        list = RemoteHostInventory()
        let first = list.begin(more: false)!
        precondition(!list.finish(stale, page: page) && list.loading && list.items.isEmpty)
        precondition(list.finish(first, page: page))
        precondition(page.after == "f" && list.items.map(\.id) == ["b", "c", "d", "f"])
        precondition(list.items[0].platform == "linux" && list.items[0].grantRevision == 1)
        precondition(list.items[0].expiration == "长期有效" && list.items[1].expiration.contains("到期"))
        precondition(list.items[0].lastSeenLabel != "未知")
        precondition(!list.items[3].ready && list.items[3].label.contains("VPN 未连接"))
        precondition(list.items[0].ready && list.items[0].label.contains("需本机确认"))
        precondition(!list.items[1].ready && list.items[1].label.contains("授权免确认"))
        precondition(!list.items[2].ready && list.items[2].label.contains("已达上限"))
        let failed = list.begin(more: false)!
        precondition(list.finish(failed) && list.hasMore && list.items.count == 4)
        let cancelled = list.begin(more: true)!
        list.cancel()
        let more = list.begin(more: true)!
        precondition(!cancelled.active && more.after == "f" && !list.finish(cancelled) && list.loading)
        let updates = try RemoteHostPage.load(site: "test", lease: "current", after: more.after) { _ in
            Data("""
            {"hosts":[
                {"id":"b","capabilities":1,"status":"busy","require_consent":false},
                {"id":"c","capabilities":2},
                {"id":"f","capabilities":1},
                {"id":"f","capabilities":1,"status":"ready"}
            ],"next_after":""}
            """.utf8)
        }
        precondition(list.finish(more, page: updates) && !list.loading && !list.hasMore)
        precondition(list.items.map(\.id) == ["b", "d", "f"] && list.items[2].ready)
        precondition(!list.items[0].ready && list.items[0].requireConsent == false)
        let malformed = try RemoteHostPage.load(site: "test", lease: "current", after: "") { _ in
            Data("""
            {"hosts":[
                {"id":"d","capabilities":1,"require_consent":0},
                {"id":"e","capabilities":1},
                {"id":"f","capabilities":2}
            ],"next_after":"f"}
            """.utf8)
        }
        let refresh = list.begin(more: false)!
        precondition(list.finish(refresh, page: malformed))
        precondition(list.items.map(\.id) == ["d", "e"])
        precondition(list.items.allSatisfy { $0.requireConsent == nil && $0.label.contains("确认方式未知") })
        precondition(list.items[0].label.hasPrefix("d · 状态未知") && !list.items[0].ready)
        let previous = list.begin(more: true)!
        let replacement = list.begin(more: false, text: "work")!
        precondition(!previous.active && !list.finish(previous, page: page) && list.items.isEmpty)
        precondition(replacement.after.isEmpty && replacement.search == "work")
        let rows = Array(repeating: #"{"id":"b","capabilities":0}"#, count: ClientContract.hostPageSize + 1).joined(separator: ",")
        for raw in ["{", #"{"hosts":[],"next_after":"f"}"#, #"{"hosts":[],"next_after":"g\n"}"#,
                    #"{"hosts":[{"id":"b","capabilities":1.0}],"next_after":""}"#,
                    #"{"hosts":[{"id":"b","capabilities":true}],"next_after":""}"#,
                    #"{"hosts":[{"id":"b","capabilities":1,"status":"ready","connect_error":null}],"next_after":""}"#,
                    #"{"hosts":[{"id":"b","capabilities":1,"name":42}],"next_after":""}"#,
                    "{\"hosts\":[\(rows)],\"next_after\":\"\"}"] {
            do {
                _ = try RemoteHostPage.load(site: "test", lease: "current", after: "f") { _ in Data(raw.utf8) }
                preconditionFailure("invalid inventory page accepted")
            } catch let error as NSError {
                precondition(error.domain == "NetGo")
                precondition(error.localizedDescription == messages["remote_invalid_page"])
            }
        }
    }
}
