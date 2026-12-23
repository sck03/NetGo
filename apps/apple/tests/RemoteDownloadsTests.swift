import Foundation

@main struct RemoteDownloadsTests {
    @MainActor static func main() async throws {
        var access = RemoteTransferAccess()
        precondition(!access.allowsUpload(access.epoch) && !access.allowsDownload(access.epoch))
        access.update(49)
        let first = access.epoch
        access.update(53) // An audio change must not cancel file selection.
        precondition(access.allowsUpload(first) && access.allowsDownload(first))
        access.cancel()
        precondition(!access.allowsUpload(first) && !access.allowsDownload(first))
        let picker = access.epoch
        access.update(33)
        access.update(49)
        precondition(!access.allowsUpload(picker))
        let menu = access.epoch
        access.update(0)
        access.update(49)
        precondition(!access.allowsDownload(menu) && access.allowsDownload(access.epoch))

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
        // Simulate process death after file.begin, including a legacy hidden part.
        let interrupted = try await store.destination("interrupted.txt")
        let partial = interrupted.deletingLastPathComponent().appendingPathComponent(".netgo-AAAAAAAAAAAAAAAAAAAAAA.part")
        try bytes.write(to: partial)
        let legacy = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: legacy, withIntermediateDirectories: true)
        try bytes.write(to: legacy.appendingPathComponent(".netgo-BBBBBBBBBBBBBBBBBBBBBB.part"))
        let restored = RemoteDownloads(root: root)
        restored.refresh()
        for _ in 0..<200 {
            if !restored.loading { break }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        precondition(restored.error.isEmpty && restored.items.map(\.url) == [completed])
        precondition(!FileManager.default.fileExists(atPath: interrupted.deletingLastPathComponent().path))
        precondition(!FileManager.default.fileExists(atPath: legacy.path))
        // A refresh during a live transfer must not reclaim its pending marker.
        let live = try await restored.destination("live.txt")
        restored.refresh()
        for _ in 0..<200 {
            if !restored.loading { break }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        precondition(FileManager.default.fileExists(atPath: live.deletingLastPathComponent().appendingPathComponent(".pending").path))
        precondition(restored.items.map(\.url) == [completed])
        restored.finish(path: live.path, succeeded: false)
    }
}
