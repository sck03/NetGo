import Foundation

@main struct RemoteDownloadsTests {
    @MainActor static func main() async throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let store = RemoteDownloads(root: root)
        let completed = try await store.destination("report.txt")
        let bytes = Data("verified".utf8)
        try bytes.write(to: completed)
        store.finish(path: completed.path, succeeded: true)
        let next = try await store.destination("report.txt")
        store.finish(path: completed.path, succeeded: false) // Retired duplicate callback.
        store.finish(path: next.path, succeeded: false)
        for _ in 0..<200 {
            if !FileManager.default.fileExists(atPath: next.deletingLastPathComponent().path),
               store.items.map(\.url) == [completed] { break }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        let persisted = try Data(contentsOf: completed)
        precondition(persisted == bytes && store.items.map(\.url) == [completed])
        precondition(!FileManager.default.fileExists(atPath: next.deletingLastPathComponent().path))
    }
}
