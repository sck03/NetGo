import Foundation
import NetGoApple

typealias RemoteActivity = () -> Bool
typealias RemoteRequest = (String, String, String, @escaping RemoteActivity) throws -> String
typealias RemoteControl = (String, String, String, String, @escaping RemoteActivity) throws -> String

// Shutdown release/unregister outlives the normal session activity flag, but
// only for the same monotonic budget used by the shared native core.
func remoteControlActivity(_ method: String, _ path: String, _ body: String,
                           running: @escaping RemoteActivity) -> RemoteActivity {
    let timeout = ng_remote_control_cleanup_timeout(method, path, body)
    guard timeout > 0 else { return running }
    let deadline = DispatchTime.now().uptimeNanoseconds + UInt64(timeout) * 1_000_000
    return { DispatchTime.now().uptimeNanoseconds < deadline }
}

// Shared by host and viewer: the native core decides which errors are retryable.
// Buffer failures remain ABI failures; backend errors travel as their JSON code.
func remoteControlReply(output: UnsafeMutablePointer<CChar>?, capacity: Int,
                        length: UnsafeMutablePointer<Int>?, call: () throws -> String) -> Int32 {
    let data: Data
    do {
        data = Data(try call().utf8)
    } catch {
        guard let encoded = try? JSONSerialization.data(withJSONObject: ["error": error.localizedDescription]) else { return -1 }
        data = encoded
    }
    guard let output, let length, !data.isEmpty, data.count <= capacity else { return -1 }
    data.withUnsafeBytes { bytes in _ = memcpy(output, bytes.baseAddress!, data.count) }
    length.pointee = data.count
    return 0
}
