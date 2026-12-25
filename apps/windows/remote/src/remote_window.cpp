#include "remote_runtime.hpp"
#include "direct_device.hpp"
#include "remote_dialogs.hpp"
#include "remote_window_ui.hpp"
#include "remote_consent.hpp"
#include "desktop_session.hpp"
#include "sharing_worker.hpp"
#include "remote_input_feedback.hpp"
#include "ui_preferences.hpp"
#include "remote_process.hpp"
#include "display_layout.hpp"
#include <shellapi.h>
#include <commctrl.h>
#include <windowsx.h>
#include "remote_input.hpp"
#include "remote_inventory.hpp"
#include "remote_video_profile.hpp"
#include "remote_viewer_session.hpp"
#include <mutex>
#include <bit>
#include <future>
#include "netgo_remote.h"
#include "netgo_remote_client.h"
#include <imm.h>
#include <uxtheme.h>
#include "remote_session_menu.hpp"
#include "remote_files.hpp"
#include "protocol_text.hpp"
#include <utility>
#include <vector>

using namespace netgo;
namespace {
constexpr UINT update = WM_APP + 51, ask = WM_APP + 52, done = WM_APP + 53, eventMessage = WM_APP + 54;
constexpr UINT sharingDone = WM_APP + 55, sharingUpdate = WM_APP + 56;
HWND window = nullptr, list = nullptr, connectButton = nullptr, hostButton = nullptr, stopButton = nullptr,
     notice = nullptr;
HWND refreshButton = nullptr, moreButton = nullptr, permissions = nullptr, mapping = nullptr, fullButton = nullptr;
uint32_t requested = NG_REMOTE_VIEW;
constexpr UINT_PTR retryTimer = 31, expiryTimer = 32;
std::chrono::steady_clock::time_point retryUntil{};
bool watchesDesktop = false;
std::string windowOwner;
uint64_t windowGeneration{};
HWND unattendedOption = nullptr, exchangeButton = nullptr;
HWND qualityOption = nullptr, sharingNotice = nullptr;
desktop::SharingWorker sharing;
std::unique_ptr<desktop::DirectDevice> directDevice;
HWND bindAddress = nullptr, deviceCode = nullptr, copyCode = nullptr, sessionOptions = nullptr;
bool pauseInput = false;
std::atomic_bool muteAudio = false;
std::string field(HWND control) {
    wchar_t value[160]{};
    GetWindowTextW(control, value, 160);
    return utf8(value);
}
const wchar_t *windowTitle() { return directDevice ? L"NetGo · 独立直连" : L"NetGo · 远程桌面"; }
bool background = false;
std::vector<Json> commands;
std::vector<std::string> remoteFiles;
bool fullscreen = false;
WINDOWPLACEMENT placement{};
LONG_PTR windowStyle = 0;
UINT dpi = 96;
desktop::remote_ui::Theme theme;
std::string selectedID, nextAfter;
int scale(int value) { return MulDiv(value, int(dpi), 96); }
void updateFont() {
    theme.refresh(dpi);
    auto next = theme.body();
    for (auto child : {list, connectButton, hostButton, refreshButton, stopButton, permissions,
                       fullButton, notice, sharingNotice, unattendedOption, exchangeButton, qualityOption, moreButton})
        SendMessageW(child, WM_SETFONT, reinterpret_cast<WPARAM>(next), TRUE);
    if (directDevice) for (auto child : {bindAddress, deviceCode, mapping, copyCode, sessionOptions})
        SendMessageW(child, WM_SETFONT, reinterpret_cast<WPARAM>(next), TRUE);
}
std::atomic_bool busy = false, closing = false, receiving = false;
remote::ViewerSession viewing;
std::thread worker;
std::mutex mutex;
std::shared_ptr<const desktop::Frame> frame;
enum class Repaint { none, image, viewport };
Repaint pendingPaint = Repaint::none; // protected by mutex, coalesced with the latest frame
std::atomic_bool updatePending = false;
void postUpdate() {
    if (!updatePending.exchange(true) && !PostMessageW(window, update, 0, 0)) updatePending = false;
}
std::string status, site;
bool statusChanged = false; // protected by mutex, independent of frame notifications
Json hosts = Json::array();
netgo::remote::InputQueue inputs;
bool listing = false, composing = false, releasingCapture = false;
using Consent = desktop::ConsentRequest;
void postStatus(std::string value) {
    if (viewing.active && ng_remote_capabilities_view_only(viewing.capabilities()))
        value += "（仅观看）";
    {
        std::lock_guard lock(mutex);
        if (status == value) return;
        status = std::move(value);
        statusChanged = true;
    }
    postUpdate();
}
desktop::remote_ui::Layout windowLayout() {
    RECT r{};
    GetClientRect(window, &r);
    return {dpi, r, fullscreen};
}
void layout() {
    InvalidateRect(window, nullptr, FALSE);
    if (fullscreen) return;
    const auto dimensions = windowLayout();
    const auto width = dimensions.width(), height = dimensions.height();
    auto move = [](HWND control, int x, int y, int w, int h) {
        MoveWindow(control, scale(x), scale(y), scale(w), scale(h), TRUE);
    };
    move(list, 32, 160, 268, directDevice ? 34 : 220);
    move(exchangeButton, width - 368, 104, 128, 34);
    move(fullButton, width - 232, 104, 96, 34);
    move(stopButton, width - 128, 104, 96, 34);
    move(qualityOption, 32, 398, 268, 220);
    move(hostButton, 32, 438, 268, 38);
    if (directDevice) {
        move(connectButton, 32, 204, 144, 38);
        move(permissions, 184, 204, 116, 38);
        move(sessionOptions, 32, 250, 268, 34);
        move(bindAddress, 32, 356, 184, 240);
        move(refreshButton, 224, 356, 76, 32);
        move(moreButton, 32, 484, 268, 34);
        move(mapping, 32, 526, 268, 30);
        move(unattendedOption, 32, 568, 268, 32);
        move(deviceCode, 348, 32, width - 530, 24);
        move(copyCode, width - 174, 26, 142, 34);
    } else {
        move(permissions, 32, 204, 268, 34);
        move(connectButton, 32, 248, 268, 38);
        move(refreshButton, 32, 356, 128, 32);
        move(moreButton, 168, 356, 132, 32);
        move(unattendedOption, 32, 488, 268, 32);
    }
    move(notice, 348, height - 84, width - 380, 22);
    move(sharingNotice, 348, height - 56, width - 380, 22);
}
desktop::layout::Rect imageRect() {
    const auto dimensions = windowLayout();
    std::lock_guard lock(mutex);
    return frame ? dimensions.image(frame->width, frame->height) : desktop::layout::Rect{};
}
bool inputEnabled() { return receiving && !pauseInput && (viewing.capabilities() & NG_REMOTE_INPUT); }
Json selectedHost() {
    auto index = SendMessageW(list, CB_GETCURSEL, 0, 0);
    std::lock_guard lock(mutex);
    return index >= 0 && std::size_t(index) < hosts.size() ? hosts[std::size_t(index)] : Json();
}
void showPermissions(uint32_t mask) {
    requested = mask;
    const auto count = std::popcount(mask) - 1;
    SetWindowTextW(permissions, count ? (L"本次权限 · 观看及 " + std::to_wstring(count) + L" 项…").c_str() : L"本次权限 · 仅观看…");
}
void selectionChanged(bool explain) {
    if (directDevice) {
        const auto invitation = field(list);
        char address[NG_DIRECT_INVITATION_SIZE]{};
        const bool valid = !invitation.empty() &&
            !ng_direct_invitation_address(directDevice->key(), invitation.c_str(), address, sizeof(address));
        EnableWindow(connectButton, !busy && valid);
        EnableWindow(permissions, !busy && valid);
        if (explain) {
            if (valid) postStatus(std::string("目标地址：") + address + "。连接后可使用对方允许的功能。");
            else postStatus(invitation.empty() ? "请粘贴对方的直连邀请。" : "邀请无效，请粘贴另一台设备的完整邀请。");
        }
        return;
    }
    showPermissions(NG_REMOTE_VIEW);
    auto host = selectedHost();
    auto caps = host.is_null() ? 0 : host.value("available_capabilities", 0u);
    EnableWindow(connectButton,
                 !busy && remote::connectableHost(host));
    EnableWindow(permissions, !busy && (caps & NG_REMOTE_VIEW));
    if (explain && !host.is_null())
        postStatus(remote::hostLabel(host) + (remote::connectableHost(host) ? "；默认仅观看，可另选本次权限。" : ""));
}
void showWindowControls(bool show) {
    for (auto child = GetWindow(window, GW_CHILD); child; child = GetWindow(child, GW_HWNDNEXT))
        ShowWindow(child, show ? SW_SHOWNA : SW_HIDE);
}
bool fitMonitor() {
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &monitor))
        return false;
    const auto &r = monitor.rcMonitor;
    return SetWindowPos(window, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top,
                        SWP_FRAMECHANGED | SWP_NOACTIVATE);
}
void restoreWindow() {
    fullscreen = false;
    // SetWindowPlacement restores the previous maximized state, if any.
    SetWindowLongPtrW(window, GWL_STYLE, windowStyle & ~WS_MAXIMIZE);
    SetWindowPlacement(window, &placement);
    SetWindowPos(window, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
    layout();
    showWindowControls(true);
}
// Capture belongs to the UI thread even after the session loses input rights.
void releaseLocalCapture() {
    if (GetCapture() != window) return;
    releasingCapture = true;
    ReleaseCapture();
    releasingCapture = false;
}
void resetInput() {
    if (inputEnabled()) inputs.push({{"type", "release"}});
    releaseLocalCapture();
}
void toggleFullscreen() {
    if (!fullscreen && (!viewing.active || !receiving))
        return;
    resetInput();
    if (!fullscreen) {
        placement.length = sizeof(placement);
        if (!GetWindowPlacement(window, &placement))
            return;
        windowStyle = GetWindowLongPtrW(window, GWL_STYLE);
        fullscreen = true;
        SetFocus(window);
        showWindowControls(false);
        SetWindowLongPtrW(window, GWL_STYLE, (windowStyle & ~(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE)) | WS_POPUP);
        if (!fitMonitor()) restoreWindow();
        InvalidateRect(window, nullptr, FALSE);
    } else {
        restoreWindow();
    }
}
void enableUnattended() {
    const auto context = pipeCall({{"action", "remote-context"}, {"site", site}}, [] { return sharing.active(); });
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
void stop() {
    resetInput();
    viewing.stop();
    {
        std::lock_guard lock(mutex);
        receiving = false;
        frame = {};
        pendingPaint = Repaint::viewport;
        inputs.clear();
        commands.clear();
    }
    EnableWindow(stopButton, FALSE);
    postStatus("正在停止观看…");
}
void queue(Json value) {
    if (!inputEnabled())
        return;
    if (!inputs.push(std::move(value))) postStatus("输入队列繁忙或内容超限，请重试");
}
void sharingStatus(std::string value) {
    auto message = std::make_unique<std::wstring>(wide(value));
    if (PostMessageW(window, sharingUpdate, 0, reinterpret_cast<LPARAM>(message.get()))) message.release();
}
uint32_t requestConsent(const std::string &user, uint32_t caps, int64_t *expires) {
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
void syncSharing(bool resetChoice = false) {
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
void changeSharing(video::MediaRuntime &media, bool disable) {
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
        sharing.start([&media, disable, unattended, address] {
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
                cb.running = [] { return sharing.active(); };
                cb.status = sharingStatus;
                cb.consent = requestConsent;
                if (directDevice) {
                    cb.direct = directDevice->key();
                    cb.bindAddress = address;
                }
                if (sharing.active()) desktop::host(media, site, std::move(cb));
            } catch (const std::exception &e) { sharingStatus(std::string("本机共享：") + e.what()); }
        }, [] { PostMessageW(window, sharingDone, 0, 0); });
    } catch (const std::exception &e) { syncSharing(true); SetWindowTextW(sharingNotice, wide(e.what()).c_str()); }
}
desktop::ViewerCallbacks viewerCallbacks(uint64_t version) {
    const auto target = window;
    return {[] { return viewing.active.load(); }, postStatus,
            [](std::shared_ptr<const desktop::Frame> value) {
                {
                    std::lock_guard lock(mutex);
                    if (!viewing.active || closing) return;
                    if (!frame || frame->width != value->width || frame->height != value->height)
                        pendingPaint = Repaint::viewport;
                    else if (pendingPaint == Repaint::none)
                        pendingPaint = Repaint::image;
                    frame = std::move(value);
                    receiving = true;
                }
                postUpdate();
            },
            [](char *out, size_t capacity, size_t *length) -> int32_t { return inputs.read(out, capacity, length); },
            [](uint32_t caps) { viewing.permissions(caps); },
            directDevice ? directDevice->key() : nullptr,
            [] {
                std::lock_guard lock(mutex);
                return std::exchange(commands, {});
            },
            [version](Json value) {
                auto p = new Json(std::move(value));
                if (!PostMessageW(window, eventMessage, version, reinterpret_cast<LPARAM>(p)))
                    delete p;
            },
            [target] { return IsWindowVisible(target) && !IsIconic(target); },
            [] { return muteAudio.load(); }};
}
void startViewer(video::MediaRuntime &media, const std::string &id, uint32_t caps) {
    if (busy || closing) return;
    const auto started = viewing.begin();
    if (!started) return;
    busy = true;
    if (worker.joinable())
        worker.join();
    pauseInput = false;
    muteAudio = false;
    {
        std::lock_guard lock(mutex);
        commands.clear();
        remoteFiles.clear();
    }
    receiving = false;
    composing = false;
    for (auto control : {connectButton, list, refreshButton, moreButton, permissions})
        EnableWindow(control, FALSE);
    EnableWindow(stopButton, TRUE);
    postStatus("正在连接远程主机…");
    worker = std::thread([&media, id, caps, version = *started] {
        try {
            desktop::view(media, site, id, caps, viewerCallbacks(version));
        } catch (const std::exception &e) {
            postStatus(std::string("远程桌面已停止：") + e.what());
        }
        viewing.stop();
        PostMessageW(window, done, version, 0);
    });
}
void refresh(bool more = false) {
    if (more && nextAfter.empty()) return;
    if (busy.exchange(true))
        return;
    if (worker.joinable())
        worker.join();
    auto previous = selectedHost();
    selectedID = previous.is_null() ? "" : previous.value("id", "");
    listing = true;
    for (auto control : {connectButton, list, refreshButton, moreButton, permissions})
        EnableWindow(control, FALSE);
    postStatus("正在刷新主机状态…");
    worker = std::thread([after = more ? nextAfter : std::string(), more] {
        try {
            auto inventory = desktop::inventory(site, after, [] { return !closing; });
            if (closing) throw Error("cancelled");
            {
                std::lock_guard lock(mutex);
                netgo::remote::mergeInventoryHosts(hosts, inventory, more);
                nextAfter = inventory.value("next_after", "");
                std::stable_sort(hosts.begin(), hosts.end(), [](const auto &a, const auto &b) {
                    return (a.value("status", "") == "ready") > (b.value("status", "") == "ready");
                });
            }
            postStatus(hosts.empty() ? (nextAfter.empty() ? "暂无已授权主机；请让对方开启共享，并由管理员授予桌面权限。" : "本页没有可连接主机，可继续加载更多。")
                                     : "选择主机开始远程协助；灰色连接按钮表示该主机暂不可连接。");
        } catch (const std::exception &e) {
            postStatus("无法刷新主机。" + netgo::remote::accessMessage(e.what()));
        }
        PostMessageW(window, done, 0, 0);
    });
}
void submit(uint64_t token, Json command) {
    if (!viewing.acceptsTransfer(token) || closing) return;
    bool accepted = false;
    {
        std::lock_guard lock(mutex);
        if (command.value("action", "") == "cancel") {
            viewing.cancelTransfers();
            commands.clear();
        }
        if (commands.size() < 4) {
            commands.push_back(std::move(command));
            accepted = true;
        }
    }
    if (!accepted) postStatus("操作尚未提交，任务队列已满，请稍后重试");
}
void exchangeMenu(bool options = false) {
    if (!viewing.active || !receiving) {
        if (options) return;
        auto folder = dataRoot() / (directDevice ? L"DirectExchange" : L"Exchange");
        secureDirectory(folder);
        ShellExecuteW(window, L"open", folder.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        return;
    }
    // Both native dialogs pump messages. A completed connection or a fresh
    // file list must not change the destination or file behind this menu.
    const auto token = viewing.transfer();
    const auto caps = viewing.capabilities();
    try {
        using desktop::SessionAction;
        const auto choice = desktop::sessionMenu(window, options ? sessionOptions : exchangeButton,
            options, bool(directDevice), caps, pauseInput, muteAudio, remoteFiles);
        if (!viewing.acceptsTransfer(token) || caps != viewing.capabilities() || closing) return;
        switch (choice.action) {
        case SessionAction::sendText:
            submit(token, {{"action", "clipboard.set"}, {"text", desktop::clipboardText()}});
            break;
        case SessionAction::receiveText:
            submit(token, {{"action", "clipboard.get"}});
            break;
        case SessionAction::upload: {
            const auto path = desktop::chooseFile(window, false);
            if (!path.empty())
                submit(token, {{"action", "upload"}, {"path", path},
                               {"name", remote::path_text(remote::utf8_path(path).filename())}});
            break;
        }
        case SessionAction::download: {
            const auto path = desktop::chooseFile(window, true, choice.name);
            if (!path.empty())
                submit(token, {{"action", "download"}, {"name", choice.name}, {"path", path}});
            break;
        }
        case SessionAction::refreshFiles:
            submit(token, {{"action", "file.list"}});
            break;
        case SessionAction::cancelTransfer:
            submit(token, {{"action", "cancel"}});
            break;
        case SessionAction::toggleInput:
            if (!pauseInput) resetInput();
            pauseInput = !pauseInput;
            postStatus(pauseInput ? "已暂停键鼠操作，可在会话选项中恢复。" : "已恢复键鼠操作。");
            break;
        case SessionAction::toggleSound:
            muteAudio = !muteAudio;
            postStatus(muteAudio ? "已静音。" : "已恢复声音。");
            break;
        case SessionAction::showAccess: {
            const auto text = L"本次允许：" + desktop::accessSummary(caps) +
                L"。\n\n灰色功能未获授权或设备不支持。需要其他权限时，请在被控端更新授权后重新连接。";
            MessageBoxW(window, text.c_str(), L"本次授权", MB_ICONINFORMATION);
            break;
        }
        case SessionAction::none: break;
        }
    } catch (const std::exception &e) {
        postStatus(e.what());
    }
}
void manageDirectGrant(HWND owner) {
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
void refreshAddresses() {
    SendMessageW(bindAddress, CB_RESETCONTENT, 0, 0);
    for (auto &ip : desktop::DirectDevice::addresses())
        SendMessageW(bindAddress, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(wide(ip).c_str()));
    SendMessageW(bindAddress, CB_SETCURSEL, 0, 0);
    syncSharing();
    EnableWindow(moreButton, !busy && GetWindowTextLengthW(bindAddress) > 0);
}
void cancelResumeWait() {
    KillTimer(window, retryTimer);
    retryUntil = {};
}
void tryResume(video::MediaRuntime &media) {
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
LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == remoteShutdownMessage()) {
        // Application exit preserves the user's next-login preference.
        PostMessageW(h, WM_CLOSE, 0, 0);
        return 0;
    }
    if (!directDevice && m == UiPreferences::changedMessage()) {
        if (!closing) syncSharing();
        return 0;
    }
    switch (m) {
    case WM_CREATE: {
        const auto data = reinterpret_cast<CREATESTRUCTW *>(l)->lpCreateParams;
        SetWindowLongPtrW(h, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(data));
        window = h;
        if (directDevice) {
            list = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
                                  0, 0, 0, 0, h, reinterpret_cast<HMENU>(1), nullptr, nullptr);
            SendMessageW(list, EM_SETLIMITTEXT, NG_DIRECT_INVITATION_SIZE - 1, 0);
            SendMessageW(list, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(L"粘贴对方的直连邀请"));
            bindAddress = CreateWindowW(WC_COMBOBOXW, L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL,
                                         0, 0, 0, 0, h, reinterpret_cast<HMENU>(13), nullptr, nullptr);
            auto label = L"本机短号   " + desktop::deviceNumber(directDevice->code());
            deviceCode = CreateWindowW(L"EDIT", label.c_str(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_READONLY | ES_AUTOHSCROLL,
                                       0, 0, 0, 0, h, nullptr, nullptr, nullptr);
            copyCode = CreateWindowW(L"BUTTON", L"复制完整设备码", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
                                     0, 0, 0, 0, h, reinterpret_cast<HMENU>(14), nullptr, nullptr);
            sessionOptions = CreateWindowW(L"BUTTON", L"会话选项与剪贴板…", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW | WS_DISABLED,
                                           0, 0, 0, 0, h, reinterpret_cast<HMENU>(15), nullptr, nullptr);
        } else list = CreateWindowW(WC_COMBOBOXW, L"",
                             WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL, 12, 12, 280,
                             200, h, reinterpret_cast<HMENU>(1), nullptr, nullptr);
        connectButton = CreateWindowW(L"BUTTON", L"连接主机", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 300, 8, 100,
                                      28, h, reinterpret_cast<HMENU>(2), nullptr, nullptr);
        hostButton = CreateWindowW(L"BUTTON", L"共享此电脑…", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 412, 8,
                                   130, 28, h, reinterpret_cast<HMENU>(3), nullptr, nullptr);
        refreshButton = CreateWindowW(L"BUTTON", L"刷新", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 554, 8, 70, 28,
                                      h, reinterpret_cast<HMENU>(4), nullptr, nullptr);
        moreButton = CreateWindowW(L"BUTTON", L"加载更多", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 314, 48, 100, 28,
                                   h, reinterpret_cast<HMENU>(11), nullptr, nullptr);
        EnableWindow(moreButton, FALSE);
        stopButton = CreateWindowW(L"BUTTON", L"停止观看", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 636, 8, 80, 28, h,
                                   reinterpret_cast<HMENU>(5), nullptr, nullptr);
        EnableWindow(stopButton, FALSE);
        permissions = CreateWindowW(L"BUTTON", L"本次权限 · 仅观看…", WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                                 12, 48, 110, 28, h, reinterpret_cast<HMENU>(6), nullptr, nullptr);
        if (directDevice) {
            mapping = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
                                      0, 0, 0, 0, h, reinterpret_cast<HMENU>(7), nullptr, nullptr);
            SendMessageW(mapping, EM_SETLIMITTEXT, 64, 0);
            SendMessageW(mapping, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(L"已映射的对外 IP@端口（可选）"));
        }
        fullButton = CreateWindowW(L"BUTTON", L"全屏 (F11)", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 554, 48, 150,
                                   28, h, reinterpret_cast<HMENU>(8), nullptr, nullptr);
        EnableWindow(fullButton, FALSE);
        unattendedOption = CreateWindowW(L"BUTTON", directDevice ? L"无人值守授权…" : L"无人值守并在登录后恢复",
                                         WS_CHILD | WS_VISIBLE | WS_TABSTOP | (directDevice ? BS_PUSHBUTTON : BS_AUTOCHECKBOX), 12, 80, 270,
                                         28, h, reinterpret_cast<HMENU>(9), nullptr, nullptr);
        exchangeButton = CreateWindowW(L"BUTTON", L"剪贴板与文件…", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 300,
                                       80, 180, 28, h, reinterpret_cast<HMENU>(10), nullptr, nullptr);
        qualityOption = CreateWindowW(L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
                                      492, 80, 200, 200, h, reinterpret_cast<HMENU>(12), nullptr, nullptr);
        for (auto label : {L"共享画质 · 默认", L"共享 · 省流 15 FPS", L"共享 · 均衡 30 FPS", L"共享 · 清晰 30 FPS", L"共享 · 流畅 60 FPS"})
            SendMessageW(qualityOption, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(label));
        notice = CreateWindowW(L"STATIC", L"", WS_CHILD | WS_VISIBLE | SS_ENDELLIPSIS, 12, 82, 790, 24, h,
                               nullptr, nullptr, nullptr);
        sharingNotice = CreateWindowW(L"STATIC", L"本机共享尚未开启", WS_CHILD | WS_VISIBLE | SS_ENDELLIPSIS,
                                      12, 138, 790, 24, h, nullptr, nullptr, nullptr);
        if (directDevice) {
            SetWindowTextW(connectButton, L"远程控制");
            SetWindowTextW(permissions, L"仅观看");
            SetWindowTextW(exchangeButton, L"本机交换目录");
            SetWindowTextW(stopButton, L"断开连接");
            SetWindowTextW(refreshButton, L"刷新 IP");
            SetWindowTextW(moreButton, L"复制邀请");
        }
        dpi = GetDpiForWindow(h);
        updateFont();
        for (auto child : {list, connectButton, hostButton, refreshButton, stopButton, permissions,
                           fullButton, notice, moreButton, sharingNotice, qualityOption, unattendedOption, exchangeButton})
            SetWindowTheme(child, L"Explorer", nullptr);
        for (auto button : {connectButton, hostButton, refreshButton, stopButton, permissions,
                            fullButton, moreButton, exchangeButton})
            SetWindowLongPtrW(button, GWL_STYLE, (GetWindowLongPtrW(button, GWL_STYLE) & ~BS_TYPEMASK) | BS_OWNERDRAW);
        if (directDevice)
            SetWindowLongPtrW(unattendedOption, GWL_STYLE,
                (GetWindowLongPtrW(unattendedOption, GWL_STYLE) & ~BS_TYPEMASK) | BS_OWNERDRAW);
        return 0;
    }
    case WM_TIMECHANGE:
    case WM_POWERBROADCAST:
        // Timers can be delayed across sleep; authorization uses wall time.
        if (m == WM_TIMECHANGE || w == PBT_APMRESUMEAUTOMATIC) {
            if (directDevice && !closing && directDevice->nextExpiry()) PostMessageW(h, WM_TIMER, expiryTimer, 0);
        }
        return m == WM_POWERBROADCAST ? TRUE : 0;
    case WM_TIMER: {
        if (!directDevice || closing) return 0;
        if (w == retryTimer) tryResume(*reinterpret_cast<video::MediaRuntime *>(GetWindowLongPtrW(h, GWLP_USERDATA)));
        if (w == expiryTimer) {
            try {
                if (directDevice->expire()) {
                    sharingStatus("已移除到期的免确认授权。");
                }
                syncSharing();
            } catch (const std::exception &e) { sharing.cancel(); KillTimer(h, expiryTimer); sharingStatus(e.what()); }
        }
        return 0;
    }
    case WM_COMMAND: {
        auto *media = reinterpret_cast<video::MediaRuntime *>(GetWindowLongPtrW(h, GWLP_USERDATA));
        if (closing || !media) return 0;
        if (!directDevice && LOWORD(w) == 6 && !busy) {
            const auto host = selectedHost();
            const uint32_t available = host.is_object() ? host.value("available_capabilities", 0u) : 0u;
            const auto mask = desktop::choosePermissions(h, requested, available);
            if (!closing && !busy) { showPermissions(mask); postStatus("本次请求：" + utf8(desktop::accessSummary(mask))); }
            return 0;
        }
        if (directDevice) {
            if (retryUntil != Clock::time_point{} && (LOWORD(w) == 3 || LOWORD(w) == 4 || LOWORD(w) == 9 ||
                (LOWORD(w) == 13 && HIWORD(w) == CBN_SELCHANGE))) {
                cancelResumeWait();
                sharingStatus("已取消本次自动恢复。");
            }
            try {
                switch (LOWORD(w)) {
                case 1: if (HIWORD(w) == EN_CHANGE && !busy) selectionChanged(true); return 0;
                case 2:
                case 6:
                    if (IsWindowEnabled(connectButton))
                        startViewer(*media, field(list), LOWORD(w) == 6 ? NG_REMOTE_VIEW : NG_REMOTE_ALL_CAPABILITIES);
                    return 0;
                case 14:
                    desktop::clipboardText(directDevice->code());
                    postStatus("完整设备码已复制。请通过可信渠道提供给被控端核对或授权。");
                    return 0;
                case 15:
                    exchangeMenu(true);
                    return 0;
                case 3:
                    if (sharing.pending()) {
                        sharing.cancel();
                        if (!directDevice->resumeAddress().empty()) directDevice->setResume({});
                        syncSharing();
                        return 0;
                    }
                    if (!field(bindAddress).empty() && MessageBoxW(h,
                        L"在选定的本机 IP 上共享当前桌面（TCP 29991）？\n请通过可信渠道发送邀请，并核对设备码。"
                        L"已授权的设备可免确认连接。停止共享或关闭窗口立即断开。",
                        L"独立直连", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES)
                        changeSharing(*media, false);
                    return 0;
                case 4:
                    if (!sharing.pending()) refreshAddresses();
                    return 0;
                case 9:
                    manageDirectGrant(h);
                    return 0;
                case 11:
                    if (!field(bindAddress).empty()) {
                        const auto external = field(mapping);
                        desktop::clipboardText(directDevice->invitation(field(bindAddress), external));
                        postStatus(external.empty() ? "邀请已复制。请确认已开启共享，并通过可信渠道发送给对方。" :
                            "已复制对外邀请。请确认该 TCP 端口已映射至所选本机 IP 的 29991；程序不会更改网络设置。");
                    }
                    return 0;
                }
            } catch (const std::exception &e) { syncSharing(); postStatus(e.what()); return 0; }
        }
        if (LOWORD(w) == 1 && HIWORD(w) == CBN_SELCHANGE && !busy)
            selectionChanged(true);
        else if (LOWORD(w) == 2 && !busy) {
            auto host = selectedHost();
            if (remote::connectableHost(host))
                startViewer(*media, host.at("id"), requested);
        } else if (LOWORD(w) == 3) {
            if (sharing.pending()) {
                sharing.cancel();
                EnableWindow(hostButton, FALSE);
                SetWindowTextW(sharingNotice, L"正在停止本机共享…");
                return 0;
            }
            if (background) { changeSharing(*media, true); return 0; }
            if (MessageBoxW(h,
                            L"允许站点管理员授权的账号申请查看和控制当前桌面？\n未勾选无人值守时，每次连接需"
                            L"要本机确认。\n文件仅在 NetGo "
                            L"交换目录内收发；剪贴板由控制端显式操作。\n无人值守共享会在关闭窗口后继续；"
                            L"点击“停止后台共享”或退出 NetGo 可停止。",
                            L"启用远程桌面", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES)
                changeSharing(*media, false);
        } else if (LOWORD(w) == 4 && !busy)
            refresh();
        else if (LOWORD(w) == 5 && viewing.active) stop();
        else if (LOWORD(w) == 8)
            toggleFullscreen();
        else if (LOWORD(w) == 9 && background && SendMessageW(unattendedOption, BM_GETCHECK, 0, 0) != BST_CHECKED)
            changeSharing(*media, true);
        else if (LOWORD(w) == 10)
            exchangeMenu();
        else if (LOWORD(w) == 11 && !busy)
            refresh(true);
        else if (LOWORD(w) == 12 && HIWORD(w) == CBN_SELCHANGE) {
            const auto choice = static_cast<size_t>(SendMessageW(qualityOption, CB_GETCURSEL, 0, 0));
            if (choice >= remote::qualityNames.size()) return 0;
            try {
                if (directDevice) desktop::DirectDevice::saveQuality(static_cast<unsigned>(choice));
                else UiPreferences::update([choice](auto& prefs) { prefs.remoteQuality = remote::qualityNames[choice]; });
                postStatus("本机共享画质已保存，下次对方连接时生效。");
            } catch (const std::exception& error) {
                syncSharing();
                postStatus(error.what());
            }
        }
        return 0;
    }
    case eventMessage: {
        std::unique_ptr<Json> e(reinterpret_cast<Json *>(l));
        if (!viewing.accepts(w) || closing) return 0;
        try {
            if (e->contains("error")) {
                if (e->value("action", "") == "input") {
                    postStatus(netgo::remote::input_feedback(e->at("error").get<std::string>()));
                    return 0;
                }
                postStatus("操作失败：" + e->at("error").get<std::string>());
                return 0;
            }
            auto action = e->value("action", "");
            if (action == "video.stats") {
                const auto title = "NetGo · 远程桌面 · " + e->at("summary").get<std::string>();
                SetWindowTextW(window, wide(title).c_str());
                return 0;
            }
            if (action == "input") return 0;
            if (action == "clipboard.get") {
                if (!(viewing.capabilities() & NG_REMOTE_CLIPBOARD)) return 0;
                desktop::clipboardText(e->at("text").get<std::string>());
                postStatus("已复制远端剪贴板");
            } else if (action == "file.list") {
                if (!(viewing.capabilities() & NG_REMOTE_DOWNLOAD)) return 0;
                remoteFiles.clear();
                for (const auto &item : e->at("files")) remoteFiles.push_back(item.at("name").get<std::string>());
                postStatus("远端文件列表已刷新，可再次打开文件菜单选择下载");
            } else if (e->contains("bytes")) {
                postStatus((e->value("done", false) ? "文件传输完成：" : "文件传输中：") +
                           std::to_string(e->at("bytes").get<uint64_t>()) + " / " +
                           std::to_string(e->at("size").get<uint64_t>()) + " 字节");
            } else
                postStatus("操作完成");
        } catch (const std::exception &e) {
            postStatus(e.what());
        }
        return 0;
    }
    case update: {
        updatePending = false;
        std::string text;
        bool changed;
        const auto dimensions = windowLayout();
        auto dirty = dimensions.viewport();
        bool redraw;
        {
            std::lock_guard lock(mutex);
            changed = std::exchange(statusChanged, false);
            if (changed) text = status;
            const auto paint = std::exchange(pendingPaint, Repaint::none);
            redraw = !frame || paint != Repaint::none;
            if (frame && paint == Repaint::image) {
                const auto r = dimensions.image(frame->width, frame->height);
                dirty = {r.left, r.top, r.right, r.bottom};
            }
        }
        if (changed) SetWindowTextW(notice, wide(text).c_str());
        const bool canExpand = fullscreen || (viewing.active && receiving);
        if (bool(IsWindowEnabled(fullButton)) != canExpand) EnableWindow(fullButton, canExpand);
        const bool connected = viewing.active && receiving;
        if (directDevice && bool(IsWindowEnabled(sessionOptions)) != connected) {
            EnableWindow(sessionOptions, connected);
            SetWindowTextW(exchangeButton, connected ? L"文件传输…" : L"本机交换目录");
        }
        if (redraw) InvalidateRect(h, &dirty, FALSE);
        return 0;
    }
    case sharingUpdate: {
        std::unique_ptr<std::wstring> text(reinterpret_cast<std::wstring *>(l));
        SetWindowTextW(sharingNotice, text->c_str());
        return 0;
    }
    case sharingDone:
        sharing.join();
        if (closing) {
            if (!busy) DestroyWindow(h);
        } else syncSharing(true);
        return 0;
    case ask: {
        std::unique_ptr<std::shared_ptr<Consent>> p(reinterpret_cast<std::shared_ptr<Consent> *>(l));
        auto &request = **p;
        std::string error;
        const bool allowed = desktop::confirmConsent(h, directDevice.get(), request,
            [] { return sharing.active() && !closing; }, error);
        if (!error.empty()) sharingStatus(std::move(error));
        if (directDevice) syncSharing();
        request.result.set_value(allowed && sharing.active() && !closing && !request.expired);
        return 0;
    }
    case done: {
        if (!listing && !viewing.finish(w)) return 0;
        if (worker.joinable())
            worker.join();
        receiving = false;
        releaseLocalCapture();
        EnableWindow(stopButton, FALSE);
        if (closing) {
            busy = false;
            if (!sharing.pending()) DestroyWindow(h);
            return 0;
        }
        if (fullscreen)
            toggleFullscreen();
        if (listing) {
            listing = false;
            SendMessageW(list, CB_RESETCONTENT, 0, 0);
            std::lock_guard lock(mutex);
            int selected = 0, index = 0;
            for (const auto &item : hosts) {
                auto name = wide(remote::hostLabel(item));
                SendMessageW(list, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(name.c_str()));
                if (item.value("id", "") == selectedID)
                    selected = index;
                ++index;
            }
            if (!hosts.empty())
                SendMessageW(list, CB_SETCURSEL, selected, 0);
        } else {
            std::lock_guard lock(mutex);
            frame = {};
            pendingPaint = Repaint::none;
            inputs.clear();
            commands.clear();
            remoteFiles.clear();
        }
        SetWindowTextW(h, windowTitle());
        busy = false;
        EnableWindow(fullButton, FALSE);
        if (directDevice) {
            EnableWindow(sessionOptions, FALSE);
            SetWindowTextW(exchangeButton, L"本机交换目录");
        }
        for (auto control : {list, refreshButton})
            EnableWindow(control, TRUE);
        EnableWindow(moreButton, directDevice ? GetWindowTextLengthW(bindAddress) > 0 : !nextAfter.empty());
        selectionChanged(false);
        InvalidateRect(h, nullptr, TRUE);
        return 0;
    }
    case WM_GETMINMAXINFO: {
        if (fullscreen) break;
        RECT r{0, 0, scale(840), scale(630)};
        AdjustWindowRectExForDpi(&r, WS_OVERLAPPEDWINDOW, FALSE, 0, dpi);
        auto limits = reinterpret_cast<MINMAXINFO *>(l);
        limits->ptMinTrackSize = {r.right - r.left, r.bottom - r.top};
        return 0;
    }
    case WM_SIZE:
        if (w != SIZE_MINIMIZED) layout();
        return 0;
    case WM_THEMECHANGED:
    case WM_SETTINGCHANGE:
        updateFont();
        InvalidateRect(h, nullptr, TRUE);
        return 0;
    case WM_CTLCOLORSTATIC:
    case WM_CTLCOLOREDIT:
    case WM_CTLCOLORLISTBOX: {
        auto dc = reinterpret_cast<HDC>(w);
        SetTextColor(dc, theme.text());
        SetBkMode(dc, TRANSPARENT);
        return reinterpret_cast<LRESULT>(reinterpret_cast<HWND>(l) == deviceCode ? theme.canvas() : theme.surface());
    }
    case WM_DRAWITEM: {
        const auto item = reinterpret_cast<DRAWITEMSTRUCT *>(l);
        if (item->CtlType == ODT_BUTTON) {
            theme.button(*item, item->hwndItem == connectButton,
                item->hwndItem == stopButton || (item->hwndItem == hostButton && (sharing.pending() || background)));
            return TRUE;
        }
        break;
    }
    case WM_DISPLAYCHANGE:
        if (fullscreen && !IsIconic(h) && !fitMonitor()) restoreWindow();
        return 0;
    case WM_DPICHANGED: {
        dpi = HIWORD(w);
        updateFont();
        if (fullscreen) {
            if (!fitMonitor()) restoreWindow();
            return 0;
        }
        auto r = reinterpret_cast<RECT *>(l);
        SetWindowPos(h, nullptr, r->left, r->top, r->right - r->left, r->bottom - r->top,
                     SWP_NOZORDER | SWP_NOACTIVATE);
        layout();
        return 0;
    }
    case WM_ERASEBKGND:
        return TRUE; // WM_PAINT owns the entire client, including the letterbox bars.
    case WM_PAINT: {
        PAINTSTRUCT paint{};
        auto dc = BeginPaint(h, &paint);
        const auto dimensions = windowLayout();
        std::shared_ptr<const desktop::Frame> visible;
        { std::lock_guard lock(mutex); visible = frame; }
        const auto r = visible && !visible->bgra.empty() ? dimensions.image(visible->width, visible->height)
                                                       : desktop::layout::Rect{};
        theme.paintBackground(dc, dimensions, paint.rcPaint, bool(directDevice), r);
        const RECT video{r.left, r.top, r.right, r.bottom};
        const bool hasImage = r.right > r.left && r.bottom > r.top;
        if (hasImage && RectVisible(dc, &video)) {
            // The shared frame pins the decoder's BGRA buffer through this single presentation.
            BITMAPINFO info{};
            info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
            info.bmiHeader.biWidth = LONG(visible->width);
            info.bmiHeader.biHeight = -LONG(visible->height);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, 0, 0, int(visible->width),
                          int(visible->height), visible->bgra.data(), &info, DIB_RGB_COLORS, SRCCOPY);
        } else if (!hasImage && !fullscreen) {
            theme.empty(dc, dimensions.viewport(), listing, viewing.active);
        }
        EndPaint(h, &paint);
        return 0;
    }
    case WM_SETCURSOR:
        if (LOWORD(l) == HTCLIENT && inputEnabled()) {
            POINT point{};
            GetCursorPos(&point);
            ScreenToClient(h, &point);
            if (desktop::layout::map(imageRect(), point.x, point.y)) {
                SetCursor(nullptr);
                return TRUE;
            }
        }
        break;
    case WM_MOUSEMOVE:
        if (inputEnabled()) {
            auto p = desktop::layout::map(imageRect(), GET_X_LPARAM(l), GET_Y_LPARAM(l), GetCapture() == h);
            if (p)
                queue({{"type", "move"}, {"x", p->x}, {"y", p->y}});
        }
        return 0;
    case WM_LBUTTONDOWN:
    case WM_LBUTTONUP:
    case WM_RBUTTONDOWN:
    case WM_RBUTTONUP:
    case WM_MBUTTONDOWN:
    case WM_MBUTTONUP:
        if (inputEnabled()) {
            auto p = desktop::layout::map(imageRect(), GET_X_LPARAM(l), GET_Y_LPARAM(l));
            bool down = m == WM_LBUTTONDOWN || m == WM_RBUTTONDOWN || m == WM_MBUTTONDOWN;
            if (!down || p) {
                if (down) {
                    SetFocus(h);
                    SetCapture(h);
                    queue({{"type", "move"}, {"x", p->x}, {"y", p->y}});
                }
                queue({{"type", "button"},
                       {"button", (m == WM_LBUTTONDOWN || m == WM_LBUTTONUP)   ? 1
                                  : (m == WM_RBUTTONDOWN || m == WM_RBUTTONUP) ? 2
                                                                               : 3},
                       {"down", down}});
            }
        }
        if ((m == WM_LBUTTONUP || m == WM_RBUTTONUP || m == WM_MBUTTONUP) &&
            !(w & (MK_LBUTTON | MK_RBUTTON | MK_MBUTTON))) releaseLocalCapture();
        return 0;
    case WM_MOUSEWHEEL:
    case WM_MOUSEHWHEEL:
        if (inputEnabled()) {
            POINT p{GET_X_LPARAM(l), GET_Y_LPARAM(l)};
            ScreenToClient(h, &p);
            if (desktop::layout::map(imageRect(), p.x, p.y))
                queue({{"type", "wheel"},
                       {"delta", GET_WHEEL_DELTA_WPARAM(w)},
                       {"horizontal", m == WM_MOUSEHWHEEL}});
        }
        return 0;
    case WM_IME_STARTCOMPOSITION:
        composing = true;
        if (viewing.active && receiving)
            queue({{"type", "release"}});
        break;
    case WM_IME_ENDCOMPOSITION:
        composing = false;
        break;
    case WM_IME_COMPOSITION:
        if (viewing.active && receiving && (l & GCS_RESULTSTR)) {
            auto ime = ImmGetContext(h);
            if (ime) {
                auto bytes = ImmGetCompositionStringW(ime, GCS_RESULTSTR, nullptr, 0);
                if (bytes > 0 && bytes <= 16384 && bytes % 2 == 0) {
                    std::wstring text(size_t(bytes) / 2, L'\0');
                    if (ImmGetCompositionStringW(ime, GCS_RESULTSTR, text.data(), DWORD(bytes)) == bytes)
                        queue({{"type", "text"}, {"text", utf8(text)}});
                }
                ImmReleaseContext(h, ime);
            }
        }
        break;
    case WM_KEYDOWN:
    case WM_KEYUP:
    case WM_SYSKEYDOWN:
    case WM_SYSKEYUP:
        if (inputEnabled() && w <= 255) {
            bool imeOpen = false;
            auto ime = ImmGetContext(h);
            if (ime) {
                imeOpen = ImmGetOpenStatus(ime) != FALSE;
                ImmReleaseContext(h, ime);
            }
            auto modifiers = (GetKeyState(VK_CONTROL) | GetKeyState(VK_MENU)) & 0x8000;
            if (!composing && !(imeOpen && !modifiers && w >= VK_SPACE && w <= 0x5a))
                queue({{"type", "key"},
                       {"code", unsigned(w)},
                       {"extended", bool(l & (1L << 24))},
                       {"down", m == WM_KEYDOWN || m == WM_SYSKEYDOWN}});
            if (!imeOpen)
                return 0;
        }
        break;
    case WM_CAPTURECHANGED:
        if (!releasingCapture && viewing.active && receiving)
            queue({{"type", "release"}});
        break;
    case WM_CANCELMODE:
    case WM_KILLFOCUS:
        resetInput();
        break;
    case WM_WTSSESSION_CHANGE:
        if (w == WTS_SESSION_LOCK || w == WTS_SESSION_LOGOFF || w == WTS_CONSOLE_DISCONNECT || w == WTS_REMOTE_DISCONNECT) {
            cancelResumeWait();
            sharing.cancel();
            if (viewing.active) stop();
            sharingStatus("用户桌面已锁定或断开，窗口共享已停止。解锁后可重新开启。");
        }
        return 0;
    case WM_CLOSE:
        closing = true;
        cancelResumeWait();
        KillTimer(h, expiryTimer);
        sharing.cancel();
        if (busy || sharing.pending()) {
            if (viewing.active) stop();
            EnableWindow(connectButton, FALSE);
            EnableWindow(hostButton, FALSE);
        } else
            DestroyWindow(h);
        return 0;
    case WM_DESTROY:
        if (watchesDesktop) WTSUnRegisterSessionNotification(h);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}
// Workers borrow the window's runtime. Stop them before MF shutdown, including on exceptions.
struct WindowSession {
    video::MediaRuntime media;
    ~WindowSession() {
        closing = true;
        releaseLocalCapture();
        viewing.stop();
        sharing.cancel();
        sharing.join();
        if (worker.joinable()) worker.join();
        if (IsWindow(window)) DestroyWindow(window);
    }
};
} // namespace
int remoteMain(HINSTANCE instance, int show, const std::wstring &siteValue, bool directMode, bool resume) {
    try {
        site = utf8(siteValue);
        if (directMode ? !site.empty() : !validSiteID(site))
            return 2;
        Handle single(CreateMutexW(nullptr, TRUE, wide("Local\\NetGoRemote-" + sid() + "-" + site).c_str()));
        if (!single.value) throw Error("无法检查远程桌面窗口状态");
        if (GetLastError() == ERROR_ALREADY_EXISTS) {
            if (auto existing = FindWindowW(remoteWindowClass(site).c_str(), nullptr)) {
                ShowWindow(existing, SW_RESTORE);
                SetForegroundWindow(existing);
            }
            return 0;
        }
        if (directMode) directDevice = std::make_unique<desktop::DirectDevice>();
        else {
            const auto context = pipeCall({{"action", "remote-context"}, {"site", site}});
            windowOwner = context.at("host_owner");
            windowGeneration = context.at("generation");
        }
        if (resume && (!directDevice || directDevice->resumeAddress().empty())) return 0;
        WSADATA ws{};
        if (WSAStartup(MAKEWORD(2, 2), &ws))
            return 1;
        struct SocketCleanup { ~SocketCleanup() { WSACleanup(); } } sockets;
        INITCOMMONCONTROLSEX common{sizeof(common), ICC_STANDARD_CLASSES};
        InitCommonControlsEx(&common);
        WNDCLASSW cls{};
        cls.hInstance = instance;
        cls.lpfnWndProc = proc;
        auto className = remoteWindowClass(site);
        cls.lpszClassName = className.c_str();
        cls.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        cls.hIcon = LoadIconW(instance, MAKEINTRESOURCEW(101));
        RegisterClassW(&cls);
        dpi = GetDpiForSystem();
        RECT initial{0, 0, scale(1040), scale(630)};
        AdjustWindowRectExForDpi(&initial, WS_OVERLAPPEDWINDOW, FALSE, 0, dpi);
        RECT workArea{};
        const bool positioned = SystemParametersInfoW(SPI_GETWORKAREA, 0, &workArea, 0);
        WindowSession session;
        window = CreateWindowExW(0, cls.lpszClassName, windowTitle(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                                 positioned ? workArea.left + std::max(0L, (workArea.right - workArea.left - initial.right + initial.left) / 2) : CW_USEDEFAULT,
                                 positioned ? workArea.top + std::max(0L, (workArea.bottom - workArea.top - initial.bottom + initial.top) / 2) : CW_USEDEFAULT,
                                 initial.right - initial.left,
                                 initial.bottom - initial.top, nullptr, nullptr, instance, &session.media);
        if (!window)
            throw Error("remote_window_failed");
        watchesDesktop = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) != FALSE;
        ShowWindow(window, show);
        syncSharing(true);
        if (directDevice) {
            selectionChanged(false);
            if (resume && watchesDesktop) {
                retryUntil = Clock::now() + std::chrono::seconds(60);
                tryResume(session.media);
            } else {
                refreshAddresses();
                postStatus("无需账号或 VPN。先选择本机地址再共享，邀请不等于授权。");
            }
        } else refresh();
        if (!watchesDesktop) sharingStatus("无法监测桌面锁定，已禁用新共享。仍可观看其他设备或停止后台共享。");
        MSG msg{};
        while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
            if ((msg.message == WM_KEYDOWN || msg.message == WM_KEYUP) && msg.wParam == VK_F11) {
                if (msg.message == WM_KEYDOWN && !(msg.lParam & (1L << 30)))
                    toggleFullscreen();
                continue;
            }
            if (GetFocus() != window && IsDialogMessageW(window, &msg))
                continue;
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        return 0;
    } catch (const std::exception &e) {
        MessageBoxW(nullptr, wide(e.what()).c_str(), L"NetGo 远程桌面", MB_ICONERROR);
        return 1;
    }
}
