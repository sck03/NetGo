#include "remote_window.hpp"

using namespace netgo;
namespace netgo::desktop {
void RemoteWindow::enableUnattended() {
    const auto context = pipeCall({{"action", "remote-context"}, {"site", site}}, [this] { return sharing.active(); });
    if (windowOwner.size() != 64 || context.at("host_owner") != windowOwner || context.at("generation") != windowGeneration)
        throw Error("连接已变化，请重新打开远程桌面确认共享");
    if (!context.value("remembered", false))
        throw Error("请先在主界面勾选记住密码并成功连接，再开启登录恢复");
    UiPreferences::update([&](auto& next) {
        if (!sharing.active() || closing || !desktop::desktopAvailable()) throw Error("cancelled");
        next.startup = next.autoConnect = true;
        next.autoConnectSite = next.unattendedSite = site;
        next.unattendedOwner = windowOwner;
    });
}

void RemoteWindow::sharingStatus(std::string value) {
    auto message = std::make_unique<std::wstring>(wide(value));
    if (PostMessageW(window, sharingUpdate, 0, reinterpret_cast<LPARAM>(message.get()))) message.release();
}

uint32_t RemoteWindow::requestConsent(const std::string &user, uint32_t caps, int64_t *expires) {
    auto request = std::make_shared<Consent>();
    request->user = user;
    request->caps = caps;
    auto future = request->result.get_future();
    auto p = std::make_unique<std::shared_ptr<Consent>>(request);
    if (!PostMessageW(window, ask, 0, reinterpret_cast<LPARAM>(p.get()))) return 0;
    p.release();
    auto until = Clock::now() + std::chrono::seconds(15);
    while (sharing.active() && Clock::now() < until) {
        if (future.wait_for(std::chrono::milliseconds(100)) != std::future_status::ready) continue;
        if (!future.get() || !sharing.active()) return 0;
        if (expires) *expires = request->expires;
        return request->caps;
    }
    request->expired = true;
    return 0;
}

void RemoteWindow::syncSharing(bool resetChoice) {
    if (directDevice) {
        KillTimer(window, expiryTimer);
        if (auto expires = directDevice->nextExpiry()) {
            auto seconds = std::clamp<int64_t>(expires - std::time(nullptr), 1, 86400);
            SetTimer(window, expiryTimer, UINT(seconds * 1000), nullptr);
        }
        const bool idle = !sharing.pending();
        EnableWindow(bindAddress, idle);
        EnableWindow(hostButton, !idle || (watchesDesktop && GetWindowTextLengthW(bindAddress) > 0));
        SetWindowTextW(unattendedOption, directDevice->resumeAddress().empty() ? L"无人值守授权…" : L"无人值守授权 · 登录恢复已开启…");
        SetWindowTextW(hostButton, idle ? L"共享此电脑…" : L"停止本机共享");
        SendMessageW(qualityOption, CB_SETCURSEL, desktop::DirectDevice::quality(), 0);
        return;
    }
    const auto prefs = UiPreferences::load();
    const bool wasBackground = background;
    background = prefs.unattendedSite == site;
    if (background != wasBackground || resetChoice)
        SendMessageW(unattendedOption, BM_SETCHECK, background ? BST_CHECKED : BST_UNCHECKED, 0);
    SendMessageW(qualityOption, CB_SETCURSEL, remote::qualityIndex(prefs.remoteQuality), 0);
    if (!sharing.pending()) {
        EnableWindow(unattendedOption, background || watchesDesktop);
        EnableWindow(hostButton, background || watchesDesktop);
        SetWindowTextW(hostButton, background ? L"停止后台共享" : L"共享此电脑…");
    }
    if (background != wasBackground)
        SetWindowTextW(sharingNotice, background ? L"已配置登录恢复，后台共享状态见主窗口" : L"后台共享已关闭");
}

void RemoteWindow::changeSharing(video::MediaRuntime &media, bool disable) {
    if (closing || sharing.pending()) return;
    if (!disable && (!watchesDesktop || !desktop::desktopAvailable())) {
        sharingStatus("未开启共享：当前用户桌面已锁定、已断开或暂不可用。");
        return;
    }
    auto address = directDevice ? field(bindAddress) : std::string();
    if (directDevice) EnableWindow(bindAddress, FALSE);
    const bool unattended = !directDevice && !disable && SendMessageW(unattendedOption, BM_GETCHECK, 0, 0) == BST_CHECKED;
    if (!directDevice) EnableWindow(unattendedOption, FALSE);
    EnableWindow(hostButton, !disable && !unattended);
    SetWindowTextW(hostButton, L"停止本机共享");
    SetWindowTextW(sharingNotice, disable ? L"正在停止后台共享…" : L"正在开启本机共享…");
    try {
        sharing.start([this, &media, disable, unattended, address] {
            try {
                if (unattended) {
                    enableUnattended();
                    return;
                }
                if (disable) {
                    pipeCall({{"action", "remote-host-stop"}, {"site", site}});
                    sharingStatus("后台共享已停止");
                    return;
                }
                if (!directDevice && UiPreferences::load().unattendedSite == site) throw Error("请先停止后台共享");
                desktop::HostCallbacks cb{};
                cb.running = [this] { return sharing.active(); };
                cb.status = [this](std::string value) { sharingStatus(std::move(value)); };
                cb.consent = [this](const std::string &user, uint32_t caps, int64_t *expires) { return requestConsent(user, caps, expires); };
                if (directDevice) {
                    cb.direct = directDevice->key();
                    cb.bindAddress = address;
                }
                if (sharing.active()) desktop::host(media, site, std::move(cb));
            } catch (const std::exception &e) { sharingStatus(std::string("本机共享：") + e.what()); }
        }, [this] { PostMessageW(window, sharingDone, 0, 0); });
    } catch (const std::exception &e) { syncSharing(true); SetWindowTextW(sharingNotice, wide(e.what()).c_str()); }
}

void RemoteWindow::manageDirectGrant(HWND owner) {
    const auto grants = directDevice->trusted();
    const auto saved = directDevice->resumeAddress();
    const auto address = field(bindAddress);
    const auto current = [&] {
        return !closing && grants == directDevice->trusted() && saved == directDevice->resumeAddress() &&
            address == field(bindAddress);
    };
    const auto choice = desktop::directGrantDialog(owner, grants, saved, address, sharing.pending());
    if (!current()) return;
    if (choice.action == desktop::GrantAction::add && !sharing.pending()) {
        const auto grant = desktop::chooseGrant(owner, directDevice->code(), grants);
        if (!grant || !current() || sharing.pending() || !desktop::desktopAvailable()) return;
        directDevice->remember(grant->peer, grant->caps, grant->days);
        sharingStatus("已授权 " + utf8(desktop::deviceNumber(grant->peer)) + " 免确认 " +
                      std::to_string(grant->days) + " 天。请开启共享，登录恢复需另行设置。");
    } else if (choice.action == desktop::GrantAction::revoke) {
        sharing.cancel();
        directDevice->forget(choice.peer);
    } else if (choice.action == desktop::GrantAction::toggleResume) {
        directDevice->setResume(saved.empty() ? address : "");
    }
    syncSharing();
}

void RemoteWindow::refreshAddresses() {
    SendMessageW(bindAddress, CB_RESETCONTENT, 0, 0);
    for (auto &ip : desktop::DirectDevice::addresses())
        SendMessageW(bindAddress, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(wide(ip).c_str()));
    SendMessageW(bindAddress, CB_SETCURSEL, 0, 0);
    syncSharing();
    EnableWindow(moreButton, !busy && GetWindowTextLengthW(bindAddress) > 0);
}

void RemoteWindow::cancelResumeWait() {
    KillTimer(window, retryTimer);
    retryUntil = {};
}

void RemoteWindow::tryResume(video::MediaRuntime &media) {
    if (closing || sharing.pending() || retryUntil == Clock::time_point{}) return;
    refreshAddresses();
    auto saved = wide(directDevice->resumeAddress());
    if (saved.empty() || directDevice->nextExpiry() <= std::time(nullptr)) { cancelResumeWait(); return; }
    auto index = SendMessageW(bindAddress, CB_FINDSTRINGEXACT, -1, reinterpret_cast<LPARAM>(saved.c_str()));
    if (index != CB_ERR) {
        cancelResumeWait();
        SendMessageW(bindAddress, CB_SETCURSEL, index, 0);
        changeSharing(media, false);
    } else if (Clock::now() >= retryUntil || !SetTimer(window, retryTimer, 2000, nullptr)) {
        cancelResumeWait();
        sharingStatus("未恢复共享：上次授权的本机 IP 不可用。请手动检查网络。");
    } else sharingStatus("正在等待上次授权的本机 IP（最多 60 秒）；刷新 IP 可取消等待。");
}
}
