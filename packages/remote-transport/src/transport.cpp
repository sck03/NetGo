#include "remote_transport.hpp"
#include <list>
#include <iterator>
#include <openssl/ssl.h>
#include <openssl/x509.h>
#include <openssl/rand.h>
#include <openssl/crypto.h>
#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
#include <mstcpip.h>
#else
#include <sys/socket.h>
#include <arpa/inet.h>
#include <unistd.h>
#include <fcntl.h>
#include <poll.h>
#include <netinet/tcp.h>
#if defined(__linux__)
#include <pthread.h>
#include <signal.h>
#endif
#include <cerrno>
#endif
#include <algorithm>
#include <chrono>
#include <cstring>
#include <stdexcept>
#include <utility>

namespace netgo::remote {
namespace {
using Clock = std::chrono::steady_clock;
struct SignalGuard {
#if defined(__linux__)
    sigset_t blocked{}, previous{};
    bool pendingBefore = false;
    SignalGuard() {
        sigemptyset(&blocked);
        sigaddset(&blocked, SIGPIPE);
        if (pthread_sigmask(SIG_BLOCK, &blocked, &previous) != 0)
            throw std::runtime_error("remote_signal_mask_failed");
        sigset_t pending{};
        sigpending(&pending);
        pendingBefore = sigismember(&pending, SIGPIPE) == 1;
    }
    ~SignalGuard() {
        // Suppress only a new SIGPIPE produced by this thread's TLS operation. Keep
        // preexisting pending signals and the caller's mask; never change a process
        // global signal handler from a reusable transport library.
        if (!pendingBefore) {
            sigset_t pending{};
            sigpending(&pending);
            if (sigismember(&pending, SIGPIPE) == 1) {
                timespec zero{};
                while (sigtimedwait(&blocked, nullptr, &zero) < 0 && errno == EINTR) {
                }
            }
        }
        pthread_sigmask(SIG_SETMASK, &previous, nullptr);
    }
#else
    SignalGuard() = default;
#endif
};
#ifdef _WIN32
using Socket = SOCKET;
constexpr Socket invalid = INVALID_SOCKET;
void close_socket(Socket s) { closesocket(s); }
bool pending() {
    auto e = WSAGetLastError();
    return e == WSAEWOULDBLOCK || e == WSAEINPROGRESS;
}
void nonblock(Socket s) {
    u_long one = 1;
    if (ioctlsocket(s, FIONBIO, &one))
        throw std::runtime_error("remote_socket_failed");
}
#else
using Socket = int;
constexpr Socket invalid = -1;
void close_socket(Socket s) { ::close(s); }
bool pending() { return errno == EWOULDBLOCK || errno == EAGAIN || errno == EINPROGRESS; }
void nonblock(Socket s) {
    auto flags = fcntl(s, F_GETFL, 0);
    if (flags < 0 || fcntl(s, F_SETFL, flags | O_NONBLOCK) < 0)
        throw std::runtime_error("remote_socket_failed");
}
#endif
struct SocketOwner {
    Socket value = invalid;
    ~SocketOwner() {
        if (value != invalid)
            close_socket(value);
    }
    SocketOwner() = default;
    explicit SocketOwner(Socket s) : value(s) {}
    SocketOwner(const SocketOwner &) = delete;
    Socket release() { return std::exchange(value, invalid); }
};
void require(bool ok, const char *error) {
    if (!ok)
        throw std::runtime_error(error);
}
void permission(const Continue &allowed) { require(allowed && allowed(), "remote_closed"); }
sockaddr_storage address(const std::string &ip, std::uint16_t port, int &length) {
    require(ip.find('\0') == std::string::npos, "remote_numeric_address_required");
    sockaddr_storage out{};
    auto *v4 = reinterpret_cast<sockaddr_in *>(&out);
    auto *v6 = reinterpret_cast<sockaddr_in6 *>(&out);
    if (inet_pton(AF_INET, ip.c_str(), &v4->sin_addr) == 1) {
        const auto ip4 = ntohl(v4->sin_addr.s_addr);
        require(ip4 != 0, "remote_wildcard_bind_forbidden");
        require(ip4 < 0xe0000000u, "remote_unicast_address_required");
        v4->sin_family = AF_INET;
        v4->sin_port = htons(port);
        length = sizeof(*v4);
        return out;
    }
    if (inet_pton(AF_INET6, ip.c_str(), &v6->sin6_addr) == 1) {
        require(!IN6_IS_ADDR_UNSPECIFIED(&v6->sin6_addr) && !IN6_IS_ADDR_V4MAPPED(&v6->sin6_addr),
                "remote_wildcard_bind_forbidden");
        require(!IN6_IS_ADDR_MULTICAST(&v6->sin6_addr), "remote_unicast_address_required");
        v6->sin6_family = AF_INET6;
        v6->sin6_port = htons(port);
        length = sizeof(*v6);
        return out;
    }
    throw std::runtime_error("remote_numeric_address_required");
}
bool readyUntil(Socket s, bool write, Clock::time_point until, const Continue &allowed) {
    do {
        permission(allowed);
        // A positive fraction of a millisecond must still block. Rounding it
        // down would repeatedly poll the socket until the deadline expires.
        auto left = std::chrono::ceil<std::chrono::milliseconds>(until - Clock::now()).count();
        auto wait = std::clamp<std::int64_t>(left, 0, 100);
#ifdef _WIN32
        fd_set f;
        FD_ZERO(&f);
        FD_SET(s, &f);
        timeval tv{};
        tv.tv_usec = static_cast<decltype(tv.tv_usec)>(wait * 1000);
        int result = select(0, write ? nullptr : &f, write ? &f : nullptr, nullptr, &tv);
        if (result < 0 && WSAGetLastError() == WSAEINTR)
            continue;
#else
        pollfd f{s, short(write ? POLLOUT : POLLIN), 0};
        int result = poll(&f, 1, int(wait));
        if (result < 0 && errno == EINTR)
            continue;
        require(!(f.revents & POLLNVAL), "remote_socket_failed");
#endif
        require(result >= 0, "remote_socket_failed");
        if (result > 0) {
            permission(allowed);
            return true;
        }
    } while (Clock::now() < until);
    return false;
}
bool ready(Socket s, bool write, std::uint32_t ms, const Continue &allowed) {
    return readyUntil(s, write, Clock::now() + std::chrono::milliseconds(ms), allowed);
}
std::shared_ptr<SSL_CTX> context() {
    std::shared_ptr<SSL_CTX> ctx(SSL_CTX_new(TLS_method()), SSL_CTX_free);
    require(bool(ctx), "remote_tls_failed");
    require(SSL_CTX_set_min_proto_version(ctx.get(), TLS1_3_VERSION) == 1 &&
                SSL_CTX_set_max_proto_version(ctx.get(), TLS1_3_VERSION) == 1,
            "remote_tls_failed");
    SSL_CTX_set_options(ctx.get(), SSL_OP_NO_COMPRESSION | SSL_OP_NO_RENEGOTIATION);
    SSL_CTX_set_session_cache_mode(ctx.get(), SSL_SESS_CACHE_OFF);
    SSL_CTX_set_num_tickets(ctx.get(), 0);
    // The viewer checks the site or invitation key pin before sending any payload.
    SSL_CTX_set_verify(ctx.get(), SSL_VERIFY_NONE, nullptr);
    return ctx;
}
void identity(SSL_CTX *ctx, const Key &seed) {
    std::unique_ptr<EVP_PKEY, decltype(&EVP_PKEY_free)> key(
        EVP_PKEY_new_raw_private_key(EVP_PKEY_ED25519, nullptr, seed.data(), seed.size()), EVP_PKEY_free);
    std::unique_ptr<X509, decltype(&X509_free)> cert(X509_new(), X509_free);
    require(key && cert, "remote_identity_failed");
    unsigned char serial[8];
    require(RAND_bytes(serial, sizeof(serial)) == 1, "remote_identity_failed");
    std::uint64_t number = 0;
    std::memcpy(&number, serial, sizeof(number));
    number &= INT64_MAX;
    require(X509_set_version(cert.get(), 2) == 1 &&
                ASN1_INTEGER_set_uint64(X509_get_serialNumber(cert.get()), number) == 1,
            "remote_identity_failed");
    require(X509_gmtime_adj(X509_getm_notBefore(cert.get()), -300) &&
                X509_gmtime_adj(X509_getm_notAfter(cert.get()), 86400),
            "remote_identity_failed");
    std::unique_ptr<X509_NAME, decltype(&X509_NAME_free)> name(X509_NAME_new(), X509_NAME_free);
    require(name && X509_NAME_add_entry_by_txt(name.get(), "CN", MBSTRING_ASC,
                                               reinterpret_cast<const unsigned char *>("NetGo device"), -1,
                                               -1, 0) == 1,
            "remote_identity_failed");
    require(X509_set_subject_name(cert.get(), name.get()) == 1 &&
                X509_set_issuer_name(cert.get(), name.get()) == 1 &&
                X509_set_pubkey(cert.get(), key.get()) == 1 && X509_sign(cert.get(), key.get(), nullptr) > 0,
            "remote_identity_failed");
    require(SSL_CTX_use_certificate(ctx, cert.get()) == 1 && SSL_CTX_use_PrivateKey(ctx, key.get()) == 1,
            "remote_identity_failed");
}
void put(std::uint8_t *p, std::uint32_t value) {
    p[0] = std::uint8_t(value >> 24);
    p[1] = std::uint8_t(value >> 16);
    p[2] = std::uint8_t(value >> 8);
    p[3] = std::uint8_t(value);
}
std::uint32_t get(const std::uint8_t *p) {
    return (std::uint32_t(p[0]) << 24) | (std::uint32_t(p[1]) << 16) | (std::uint32_t(p[2]) << 8) | p[3];
}
} // namespace
struct Connection::Impl {
    SocketOwner socket;
    std::shared_ptr<SSL_CTX> context;
    std::unique_ptr<SSL, decltype(&SSL_free)> tls{nullptr, SSL_free};
    Continue allowed;
    std::array<std::uint8_t, 12> header{};
    std::size_t headerBytes = 0, bodyBytes = 0;
    Message incoming{};
    bool headerReady = false, reading = false;
    Clock::time_point readDeadline;
    std::vector<std::uint8_t> picture;
    std::size_t pictureBytes = 0;
    Clock::time_point pictureDeadline;
    struct Output {
        bool interactive = false;
        std::array<std::uint8_t, 12> header{'N', 'G', 'R', '3'};
        std::array<std::uint8_t, 8> fragment{};
        bool fragmented = false;
        std::size_t fragmentOffset = 0;
        std::vector<uint8_t> bytes;
        std::size_t mediaSize = 0;
        std::size_t size() const { return mediaSize ? mediaSize : bytes.size(); }
        std::size_t bodySize() const { return fragmented ? 8 + std::min(media_fragment_bytes, mediaSize - fragmentOffset) : size(); }
        void nextFragment() {
            put(header.data() + 4, static_cast<std::uint32_t>(Kind::video_fragment));
            put(header.data() + 8, static_cast<std::uint32_t>(bodySize()));
            put(fragment.data(), static_cast<std::uint32_t>(mediaSize));
            put(fragment.data() + 4, static_cast<std::uint32_t>(fragmentOffset));
            offset = 0;
        }
        std::size_t offset = 0;
        Clock::time_point deadline;
    };
    // Stable nodes preserve SSL_write retry buffer addresses during insertion.
    std::list<Output> output;
    std::unique_ptr<std::uint8_t[]> media;
    std::size_t outputBytes = 0;
    bool outputWantsWrite = true;
    void checkOutput(Kind type, std::size_t size) const {
        permission(allowed);
        require(validMessage(type, size), "remote_invalid_message");
        require(output.size() < 64 && outputBytes + size + 12 <= 2 * max_message,
                "remote_output_backpressure");
    }
    Impl(SocketOwner &&s, std::shared_ptr<SSL_CTX> ctx, Continue check)
        : socket(s.release()), context(std::move(ctx)), tls(SSL_new(context.get()), SSL_free),
          allowed(std::move(check)) {
        require(bool(tls) && SSL_set_fd(tls.get(), int(socket.value)) == 1, "remote_tls_failed");
        nonblock(socket.value);
        int one = 1;
        require(setsockopt(socket.value, IPPROTO_TCP, TCP_NODELAY, reinterpret_cast<const char *>(&one),
                           sizeof(one)) == 0,
                "remote_socket_failed");
#ifdef SO_NOSIGPIPE
        require(setsockopt(socket.value, SOL_SOCKET, SO_NOSIGPIPE, reinterpret_cast<const char *>(&one),
                           sizeof(one)) == 0,
                "remote_socket_failed");
#endif
    }
    void wait(int result, Clock::time_point deadline) {
        auto error = SSL_get_error(tls.get(), result);
        require(error == SSL_ERROR_WANT_READ || error == SSL_ERROR_WANT_WRITE, "remote_connection_failed");
        require(Clock::now() < deadline && readyUntil(socket.value, error == SSL_ERROR_WANT_WRITE, deadline, allowed),
                "remote_transport_timeout");
    }
    void handshake(bool server) {
        [[maybe_unused]] SignalGuard signals;
        auto deadline = Clock::now() + std::chrono::seconds(5);
        for (;;) {
            permission(allowed);
            int r = server ? SSL_accept(tls.get()) : SSL_connect(tls.get());
            if (r == 1)
                return;
            wait(r, deadline);
        }
    }
    void transfer(void *data, std::size_t count, bool write, Clock::time_point deadline) {
        [[maybe_unused]] SignalGuard signals;
        auto p = static_cast<unsigned char *>(data);
        while (count) {
            permission(allowed);
            std::size_t n = 0;
            int r = write ? SSL_write_ex(tls.get(), p, count, &n) : SSL_read_ex(tls.get(), p, count, &n);
            if (r != 1) {
                wait(r, deadline);
                continue;
            }
            require(n > 0 && n <= count, "remote_connection_failed");
            p += n;
            count -= n;
        }
    }
};
Connection::Connection(std::unique_ptr<Impl> p) : impl_(std::move(p)) {}
Connection::~Connection() = default;
Connection::Connection(Connection &&) noexcept = default;
Connection &Connection::operator=(Connection &&) noexcept = default;
Connection Connection::connect(const std::string &ip, std::uint16_t port, const Key &host, Continue allowed,
                               const Key *client_identity) {
    permission(allowed);
    require(port != 0, "remote_invalid_port");
    int length = 0;
    auto addr = address(ip, port, length);
    SocketOwner socket(::socket(addr.ss_family, SOCK_STREAM, IPPROTO_TCP));
    require(socket.value != invalid, "remote_socket_failed");
    nonblock(socket.value);
    if (::connect(socket.value, reinterpret_cast<sockaddr *>(&addr), length) != 0) {
        require(pending() && ready(socket.value, true, 5000, allowed), "remote_connect_failed");
        int err = 0;
#ifdef _WIN32
        int n = sizeof(err);
#else
        socklen_t n = sizeof(err);
#endif
        require(getsockopt(socket.value, SOL_SOCKET, SO_ERROR, reinterpret_cast<char *>(&err), &n) == 0 &&
                    err == 0,
                "remote_connect_failed");
    }
    auto ctx = context();
    if (client_identity) identity(ctx.get(), *client_identity);
    auto p = std::make_unique<Impl>(std::move(socket), std::move(ctx), std::move(allowed));
    p->handshake(false);
    Connection result(std::move(p));
    auto actual = result.peerKey();
    require(CRYPTO_memcmp(actual.data(), host.data(), host.size()) == 0, "remote_host_identity_failed");
    return result;
}
Key Connection::peerKey() const {
    std::unique_ptr<X509, decltype(&X509_free)> cert(SSL_get1_peer_certificate(impl_->tls.get()), X509_free);
    require(bool(cert), "remote_host_identity_failed");
    auto key = X509_get0_pubkey(cert.get());
    Key actual{};
    std::size_t n = actual.size();
    require(key && EVP_PKEY_is_a(key, "ED25519") &&
                EVP_PKEY_get_raw_public_key(key, actual.data(), &n) == 1 && n == actual.size(),
            "remote_host_identity_failed");
    return actual;
}
Key Connection::exporter() const {
    Key key{};
    constexpr char label[] = "EXPORTER-NetGo-remote-v1";
    require(SSL_export_keying_material(impl_->tls.get(), key.data(), key.size(), label, sizeof(label) - 1,
                                       nullptr, 0, 0) == 1,
            "remote_exporter_failed");
    return key;
}
void Connection::authorize(Continue allowed) {
    permission(allowed);
    impl_->allowed = std::move(allowed);
}
void Connection::send(const Message &message) {
    require(impl_->output.empty(), "remote_output_pending");
    auto kind = static_cast<std::uint32_t>(message.kind);
    require(validMessage(message.kind, message.body.size()), "remote_invalid_message");
    auto deadline = Clock::now() + std::chrono::seconds(3);
    std::array<std::uint8_t, 12> header{'N', 'G', 'R', '3'};
    put(header.data() + 4, kind);
    put(header.data() + 8, std::uint32_t(message.body.size()));
    impl_->transfer(header.data(), header.size(), true, deadline);
    if (!message.body.empty())
        impl_->transfer(const_cast<std::uint8_t *>(message.body.data()), message.body.size(), true, deadline);
}
void Connection::enqueue(Message message) {
    queue(std::move(message), 0);
}
void Connection::queue(Message message, std::size_t mediaSize) {
    auto kind = static_cast<std::uint32_t>(message.kind);
    auto size = mediaSize ? mediaSize : message.body.size();
    auto &p = *impl_;
    p.checkOutput(message.kind, size);
    Impl::Output item;
    item.interactive = message.kind == Kind::input || message.kind == Kind::input_release ||
                       message.kind == Kind::input_result || message.kind == Kind::renew ||
                       message.kind == Kind::ping || message.kind == Kind::close ||
                       message.kind == Kind::keyframe_request;
    put(item.header.data() + 4, kind);
    put(item.header.data() + 8, std::uint32_t(size));
    item.bytes = std::move(message.body);
    item.mediaSize = mediaSize;
    if (message.kind == Kind::video && mediaSize) {
        item.fragmented = true;
        item.nextFragment();
    }
    item.deadline = Clock::now() + std::chrono::seconds(3);
    p.outputBytes += size + item.header.size();
    // Never move the front: OpenSSL may require an exact retry even before its
    // offset advances. Preserve order within both control and media/file lanes.
    auto position = p.output.end();
    if (item.interactive && !p.output.empty()) {
        position = std::next(p.output.begin());
        while (position != p.output.end() && position->interactive) ++position;
    }
    p.output.insert(position, std::move(item));
}
std::uint8_t *Connection::mediaBuffer() {
    require(!outputPending(), "remote_output_backpressure");
    if (!impl_->media) impl_->media.reset(new std::uint8_t[max_message]);
    return impl_->media.get();
}
void Connection::enqueueMedia(Kind kind, std::size_t size) {
    require(!outputPending(), "remote_output_backpressure");
    require(impl_->media && size && (kind == Kind::video || kind == Kind::audio), "remote_invalid_media");
    queue({kind, {}}, size);
}
bool Connection::outputPending() const { return !impl_->output.empty(); }
void Connection::waitOutput(std::uint32_t idle_ms) {
    require(idle_ms <= 100, "remote_invalid_timeout");
    auto &p = *impl_;
    if (!p.output.empty()) ready(p.socket.value, p.outputWantsWrite, idle_ms, p.allowed);
}
bool Connection::flush() {
    [[maybe_unused]] SignalGuard signals;
    auto &p = *impl_;
    // Bound work per iteration so input, revocation and audio retain service time.
    for (unsigned budget = 0; budget < 8 && !p.output.empty(); ++budget) {
        permission(p.allowed);
        auto &item = p.output.front();
        require(Clock::now() < item.deadline, "remote_transport_timeout");
        auto header = item.offset < item.header.size();
        auto offset = header ? item.offset : item.offset - item.header.size();
        const bool prefix = !header && item.fragmented && offset < item.fragment.size();
        auto data = header ? item.header.data() : prefix ? item.fragment.data() : item.mediaSize ? p.media.get() : item.bytes.data();
        auto size = header ? item.header.size() : prefix ? item.fragment.size() : item.bodySize();
        if (!header && item.fragmented && !prefix) { data += item.fragmentOffset; offset -= item.fragment.size(); size -= item.fragment.size(); }
        auto count = std::min<std::size_t>(16384, size - offset);
        std::size_t n = 0;
        int result = SSL_write_ex(p.tls.get(), data + offset, count, &n);
        if (result != 1) {
            auto error = SSL_get_error(p.tls.get(), result);
            require(error == SSL_ERROR_WANT_READ || error == SSL_ERROR_WANT_WRITE,
                    "remote_connection_failed");
            p.outputWantsWrite = error == SSL_ERROR_WANT_WRITE;
            return false;
        }
        require(n > 0 && n <= count, "remote_connection_failed");
        p.outputWantsWrite = true;
        item.offset += n;
        if (item.offset == item.header.size() + item.bodySize()) {
            if (item.fragmented) {
                item.fragmentOffset += item.bodySize() - item.fragment.size();
                if (item.fragmentOffset < item.mediaSize) {
                    item.nextFragment();
                    auto position = std::next(p.output.begin());
                    while (position != p.output.end() && position->interactive) ++position;
                    p.output.splice(position, p.output, p.output.begin());
                    continue;
                }
            }
            p.outputBytes -= item.header.size() + item.size();
            p.output.pop_front();
        }
    }
    return p.output.empty();
}
bool Connection::receive(Message &message, std::uint32_t idle_ms) {
    [[maybe_unused]] SignalGuard signals;
    require(idle_ms <= 30000, "remote_invalid_timeout");
    auto &p = *impl_;
    auto until = Clock::now() + std::chrono::milliseconds(idle_ms);
    for (;;) {
        permission(p.allowed);
        if (!p.picture.empty()) require(Clock::now() < p.pictureDeadline, "remote_transport_timeout");
        if (p.reading)
            require(Clock::now() < p.readDeadline, "remote_transport_timeout");
        auto *dest = p.headerReady ? p.incoming.body.data() + p.bodyBytes : p.header.data() + p.headerBytes;
        auto remaining =
            p.headerReady ? p.incoming.body.size() - p.bodyBytes : p.header.size() - p.headerBytes;
        std::size_t n = 0;
        int result = SSL_read_ex(p.tls.get(), dest, remaining, &n);
        if (result != 1) {
            auto error = SSL_get_error(p.tls.get(), result);
            require(error == SSL_ERROR_WANT_READ || error == SSL_ERROR_WANT_WRITE,
                    "remote_connection_failed");
            auto end = p.reading ? std::min(until, p.readDeadline) : until;
            if (Clock::now() >= end || !readyUntil(p.socket.value, error == SSL_ERROR_WANT_WRITE, end, p.allowed)) {
                if (p.reading)
                    require(Clock::now() < p.readDeadline, "remote_transport_timeout");
                return false;
            }
            continue;
        }
        require(n > 0 && n <= remaining, "remote_connection_failed");
        if (!p.reading) {
            p.reading = true;
            p.readDeadline = Clock::now() + std::chrono::seconds(3);
        }
        if (p.headerReady)
            p.bodyBytes += n;
        else {
            p.headerBytes += n;
            if (p.headerBytes == p.header.size()) {
                auto kind = get(p.header.data() + 4), size = get(p.header.data() + 8);
                require(std::memcmp(p.header.data(), "NGR3", 4) == 0 && validMessage(static_cast<Kind>(kind), size), "remote_invalid_message");
                p.incoming.kind = static_cast<Kind>(kind);
                p.incoming.body.resize(size);
                p.headerReady = true;
            }
        }
        if (p.headerReady && p.bodyBytes == p.incoming.body.size()) {
            permission(p.allowed);
            p.headerBytes = p.bodyBytes = 0;
            p.headerReady = p.reading = false;
            if (p.incoming.kind == Kind::video_fragment) {
                const auto &body = p.incoming.body;
                require(body.size() > 8 && body.size() <= media_fragment_bytes + 8, "remote_invalid_message");
                const auto total = get(body.data()), at = get(body.data() + 4);
                require(total && total <= max_message && at == p.pictureBytes && at < total && body.size() - 8 <= total - at, "remote_invalid_message");
                if (p.picture.empty()) { p.picture.resize(total); p.pictureDeadline = Clock::now() + std::chrono::seconds(3); }
                require(p.picture.size() == total, "remote_invalid_message");
                std::copy(body.begin() + 8, body.end(), p.picture.begin() + at);
                p.pictureBytes += body.size() - 8;
                p.incoming.body.clear();
                if (p.pictureBytes != total) continue;
                message.kind = Kind::video;
                message.body.swap(p.picture);
                p.picture.clear(); p.pictureBytes = 0;
                return true;
            }
            require(p.incoming.kind != Kind::video || p.picture.empty(), "remote_invalid_message");
            message.kind = p.incoming.kind;
            message.body.swap(p.incoming.body);
            p.incoming.body.clear();
            return true;
        }
    }
}
bool validEndpoint(const std::string &ip, uint16_t port) noexcept {
    if (!port || ip.empty() || ip.size() > 45) return false;
    try {
        int length = 0;
        address(ip, port, length);
        return true;
    } catch (...) { return false; }
}
struct Listener::Impl {
    SocketOwner socket;
    std::shared_ptr<SSL_CTX> context;
    Continue allowed;
    std::uint16_t port{};
};
Listener::Listener(const std::string &ip, std::uint16_t port, const Key &seed, Continue allowed,
                   bool require_client_identity)
    : impl_(std::make_unique<Impl>()) {
    permission(allowed);
    int length = 0;
    auto addr = address(ip, port, length);
    impl_->allowed = std::move(allowed);
    impl_->context = context();
    identity(impl_->context.get(), seed);
    if (require_client_identity) {
        // TLS CertificateVerify proves possession. A self-signed leaf is an identity,
        // NOT a grant: the host must authorize its exact key before opening media.
        SSL_CTX_set_verify(impl_->context.get(), SSL_VERIFY_PEER | SSL_VERIFY_FAIL_IF_NO_PEER_CERT,
            [](int ok, X509_STORE_CTX *store) -> int {
                return X509_STORE_CTX_get_error_depth(store) == 0 &&
                    (ok || X509_STORE_CTX_get_error(store) == X509_V_ERR_DEPTH_ZERO_SELF_SIGNED_CERT);
            });
    }
    impl_->socket.value = ::socket(addr.ss_family, SOCK_STREAM, IPPROTO_TCP);
    require(impl_->socket.value != invalid, "remote_socket_failed");
#ifdef _WIN32
    BOOL exclusive = TRUE;
    require(setsockopt(impl_->socket.value, SOL_SOCKET, SO_EXCLUSIVEADDRUSE,
                       reinterpret_cast<const char *>(&exclusive), sizeof(exclusive)) == 0,
            "remote_socket_failed");
#else
    // Allow a stopped host to rebind while prior connections finish TIME_WAIT.
    // SO_REUSEPORT is deliberately absent: a live listener remains exclusive.
    int reuse = 1;
    require(setsockopt(impl_->socket.value, SOL_SOCKET, SO_REUSEADDR, &reuse, sizeof(reuse)) == 0,
            "remote_socket_failed");
#endif
    require(bind(impl_->socket.value, reinterpret_cast<sockaddr *>(&addr), length) == 0 &&
                listen(impl_->socket.value, 2) == 0,
            "remote_bind_failed");
    nonblock(impl_->socket.value);
#ifdef _WIN32
    int n = sizeof(addr);
#else
    socklen_t n = sizeof(addr);
#endif
    require(getsockname(impl_->socket.value, reinterpret_cast<sockaddr *>(&addr), &n) == 0,
            "remote_socket_failed");
    impl_->port = ntohs(addr.ss_family == AF_INET ? reinterpret_cast<sockaddr_in *>(&addr)->sin_port
                                                  : reinterpret_cast<sockaddr_in6 *>(&addr)->sin6_port);
}
Listener::~Listener() = default;
std::uint16_t Listener::port() const { return impl_->port; }
std::unique_ptr<Connection> Listener::accept(std::uint32_t idle_ms) {
    require(idle_ms <= 30000, "remote_invalid_timeout");
    if (!ready(impl_->socket.value, false, idle_ms, impl_->allowed))
        return {};
    SocketOwner socket(::accept(impl_->socket.value, nullptr, nullptr));
    require(socket.value != invalid, "remote_accept_failed");
    auto p = std::make_unique<Connection::Impl>(std::move(socket), impl_->context, impl_->allowed);
    p->handshake(true);
    return std::unique_ptr<Connection>(new Connection(std::move(p)));
}
} // namespace netgo::remote
