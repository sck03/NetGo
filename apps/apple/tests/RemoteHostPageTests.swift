import Foundation

@main
struct RemoteHostPageTests {
    static func main() throws {
        let data = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2]))
        let messages = try JSONDecoder().decode([String: String].self, from: data)
        precondition(!messages.isEmpty && remoteAccessMessage("future_code") == "future_code")
        for (code, message) in messages { precondition(remoteAccessMessage(code) == message, code) }
        let contract = try String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
        let page = try RemoteHostPage.load(site: "test", after: "a") { method, path, body in
            precondition(method == "POST" && path == "/desktop/remote/call")
            let envelope = try JSONSerialization.jsonObject(with: Data(body.utf8)) as? [String: Any]
            precondition(envelope?["Path"] as? String == "/netgo/v2/remote?after=a")
            return contract
        }
        var list = RemoteHostInventory()
        precondition(list.begin(more: true) == nil)
        let stale = list.begin(more: false)!
        list = RemoteHostInventory()
        let first = list.begin(more: false)!
        precondition(!list.finish(stale, page: page) && list.loading && list.items.isEmpty)
        precondition(list.finish(first, page: page))
        precondition(page.after == "e" && list.items.map(\.id) == ["b", "c", "d"])
        precondition(list.items[0].ready && list.items[0].label.contains("需本机确认"))
        precondition(!list.items[1].ready && list.items[1].label.contains("授权免确认"))
        precondition(!list.items[2].ready && list.items[2].label.contains("已达上限"))
        let failed = list.begin(more: false)!
        precondition(list.finish(failed) && list.hasMore && list.items.count == 3)
        let cancelled = list.begin(more: true)!
        list.cancel()
        let more = list.begin(more: true)!
        precondition(more.after == "e" && !list.finish(cancelled) && list.loading)
        let updates = try RemoteHostPage.load(site: "test", after: more.after) { _, _, _ in
            """
            {"hosts":[
                {"id":"b","available_capabilities":1,"status":"busy","require_consent":false},
                {"id":"c","available_capabilities":2},
                {"id":"f","available_capabilities":1},
                {"id":"f","available_capabilities":1,"status":"ready"}
            ],"next_after":""}
            """
        }
        precondition(list.finish(more, page: updates) && !list.loading && !list.hasMore)
        precondition(list.items.map(\.id) == ["b", "d", "f"] && list.items[2].ready)
        precondition(!list.items[0].ready && list.items[0].requireConsent == false)
        let malformed = try RemoteHostPage.load(site: "test", after: "") { _, _, _ in
            """
            {"hosts":[
                {"id":"d","available_capabilities":1,"require_consent":0},
                {"id":"e","available_capabilities":1},
                {"id":"f","available_capabilities":2}
            ],"next_after":"f"}
            """
        }
        let refresh = list.begin(more: false)!
        precondition(list.finish(refresh, page: malformed))
        precondition(list.items.map(\.id) == ["d", "e"])
        precondition(list.items.allSatisfy { $0.requireConsent == nil && $0.label.contains("确认方式未知") })
        precondition(list.items[0].label.hasPrefix("d · 状态未知") && !list.items[0].ready)
        let rows = Array(repeating: #"{"id":"b","available_capabilities":0}"#, count: 51).joined(separator: ",")
        for raw in ["{", #"{"hosts":[],"next_after":"f"}"#, #"{"hosts":[],"next_after":"g\n"}"#,
                    #"{"hosts":[{"id":"b","available_capabilities":1.0}],"next_after":""}"#,
                    #"{"hosts":[{"id":"b","available_capabilities":true}],"next_after":""}"#,
                    #"{"hosts":[{"id":"b","available_capabilities":1,"status":"ready","connect_error":null}],"next_after":""}"#,
                    #"{"hosts":[{"id":"b","available_capabilities":1,"name":42}],"next_after":""}"#,
                    "{\"hosts\":[\(rows)],\"next_after\":\"\"}"] {
            do {
                _ = try RemoteHostPage.load(site: "test", after: "f") { _, _, _ in raw }
                preconditionFailure("invalid inventory page accepted")
            } catch let error as NSError {
                precondition(error.domain == "NetGo")
                precondition(error.localizedDescription == messages["remote_invalid_page"])
            }
        }
    }
}
