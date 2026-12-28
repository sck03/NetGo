// File menus, pickers and storage preparation may outlive the initiating viewer.
// Restoring a permission must not resurrect work cancelled while it was absent.
struct RemoteTransferAccess {
    private(set) var capabilities: UInt32 = 0
    private(set) var epoch: UInt64 = 0

    mutating func update(_ bits: UInt32) {
        if bits == 0 || capabilities & ~bits & (ClientContract.upload | ClientContract.download) != 0 { cancel() }
        capabilities = bits
    }
    mutating func cancel() { epoch &+= 1 }
    func allowsUpload(_ version: UInt64) -> Bool { version == epoch && capabilities & ClientContract.upload != 0 }
    func allowsDownload(_ version: UInt64) -> Bool { version == epoch && capabilities & ClientContract.download != 0 }
}
