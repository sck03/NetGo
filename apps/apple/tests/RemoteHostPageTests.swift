import Foundation

@main
struct RemoteHostPageTests {
    static func main() throws {
        let page = try RemoteHostPage.load(site: "test", after: "a") { method, path, body in
            precondition(method == "POST" && path == "/desktop/remote/call")
            let envelope = try JSONSerialization.jsonObject(with: Data(body.utf8)) as? [String: Any]
            precondition(envelope?["Path"] as? String == "/netgo/v2/remote?after=a")
            return """
            {"hosts":[
                {"id":"b","available_capabilities":1,"status":"ready","require_consent":true},
                {"id":"c","available_capabilities":3,"status":"busy","require_consent":false},
                {"id":"d","available_capabilities":1,"require_consent":0},
                {"id":"e","available_capabilities":1},
                {"id":"f","available_capabilities":2}
            ],"next_after":"f"}
            """
        }
        precondition(page.after == "f" && page.items.map(\.id) == ["b", "c", "d", "e"])
        precondition(page.items[0].ready && page.items[0].label.contains("需本机确认"))
        precondition(!page.items[1].ready && page.items[1].label.contains("授权免确认"))
        precondition(page.items.dropFirst(2).allSatisfy { $0.requireConsent == nil && $0.label.contains("确认方式未知") })
        do {
            _ = try RemoteHostPage.load(site: "test", after: "f") { _, _, _ in
                #"{"hosts":[],"next_after":"f"}"#
            }
            preconditionFailure("non-advancing cursor accepted")
        } catch let error as NSError {
            precondition(error.domain == "NetGo")
        }
    }
}
