import Foundation
import Observation

/// A directory is usable only for one live site lease. Favorites are scoped to
/// the account, while history never leaves the current app process.
@MainActor @Observable final class HostDirectory {
    struct Access: Equatable {
        let site, user, lease: String
        var account: String { "favorites/\(site)/\(user)" }
    }
    enum Filter: String, CaseIterable {
        case all = "全部", favorites = "收藏", recent = "最近"
    }

    private(set) var access: Access?
    private(set) var error = ""
    private(set) var search = ""
    private(set) var selection: HostItem?
    private(set) var favorites = Set<String>()
    private var inventory = RemoteHostInventory()
    private var recent = [String: [String]]()
    private var waiting = false
    @ObservationIgnored private var delay: Task<Void, Never>?
    @ObservationIgnored private var request: RemoteRequest?
    @ObservationIgnored private var visible = false
    @ObservationIgnored private let defaults: UserDefaults
    var permissions = ClientContract.defaultPermissions
    var filter = Filter.all { didSet { select(nil) } }
    var readyOnly = false { didSet { select(nil) } }

    init(defaults: UserDefaults = .standard) { self.defaults = defaults }
    var loading: Bool { waiting || inventory.loading }
    var hasMore: Bool { inventory.hasMore }
    var count: Int { inventory.items.count }
    var readyCount: Int { inventory.items.lazy.filter(\.ready).count }

    var rows: [HostItem] {
        guard let access else { return [] }
        let items = inventory.items.filter { !readyOnly || $0.ready }
        switch filter {
        case .recent:
            let byID = Dictionary(uniqueKeysWithValues: items.map { ($0.id, $0) })
            return (recent[access.account] ?? []).compactMap { byID[$0] }
        case .favorites, .all:
            return items.filter { filter == .all || favorites.contains($0.id) }
                .sorted { $0.ready && !$1.ready }
        }
    }

    func activate(_ access: Access?, request: RemoteRequest? = nil) {
        guard self.access != access else { return }
        cancel()
        self.access = access
        self.request = request
        search = ""
        filter = .all
        readyOnly = false
        error = ""
        inventory.reset(search: "")
        favorites = Set(access.flatMap { defaults.stringArray(forKey: $0.account) } ?? [])
        if visible { load() }
    }

    func setVisible(_ value: Bool) {
        guard visible != value else { return }
        visible = value
        if value { load() } else { cancel() }
    }

    func select(_ host: HostItem?) {
        guard selection != host else { return }
        selection = host
        permissions = host.map { ClientContract.defaultPermissions & UInt32($0.capabilities) } ?? ClientContract.defaultPermissions
    }

    func toggleFavorite(_ host: HostItem) {
        guard let access, inventory.items.contains(host) else { return }
        if favorites.remove(host.id) == nil { favorites.insert(host.id) }
        else if filter == .favorites, selection?.id == host.id { select(nil) }
        defaults.set(favorites.sorted(), forKey: access.account)
    }

    func visited(_ id: String) {
        guard let access else { return }
        let previous = (recent[access.account] ?? []).filter { $0 != id }
        recent[access.account] = [id] + previous.prefix(11)
    }

    private func cancel() {
        delay?.cancel()
        delay = nil
        waiting = false
        inventory.cancel()
        select(nil)
    }

    func searchFor(_ text: String) {
        guard access != nil, text != search else { return }
        cancel()
        search = text
        error = ""
        inventory.reset(search: text)
        waiting = true
        delay = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
            self?.waiting = false
            self?.load()
        }
    }

    func load(more: Bool = false) {
        guard visible, let access, let request, !loading,
              let query = inventory.begin(more: more, text: search) else { return }
        error = ""
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let result = Result {
                try RemoteHostPage.load(site: access.site, lease: access.lease, after: query.after, search: query.search) {
                    try request($0, { query.active })
                }
            }
            Task { @MainActor in
                guard let self, query.active else { return }
                switch result {
                case .success(let page):
                    guard self.inventory.finish(query, page: page) else { return }
                    if let old = self.selection, !self.inventory.items.contains(old) { self.select(nil) }
                case .failure(let failure):
                    if self.inventory.finish(query) { self.error = remoteAccessMessage(failure.localizedDescription) }
                }
            }
        }
    }
}
