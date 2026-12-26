#include "remote_window.hpp"

using namespace netgo;
namespace netgo::desktop {
void RemoteWindow::postStatus(std::string value) {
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

void RemoteWindow::stop() {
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

void RemoteWindow::queue(Json value) {
    if (!inputEnabled())
        return;
    if (!inputs.push(std::move(value))) postStatus("输入队列繁忙或内容超限，请重试");
}

desktop::ViewerCallbacks RemoteWindow::viewerCallbacks(uint64_t version) {
    const auto target = window;
    return {[this] { return viewing.active.load(); }, [this](std::string value) { postStatus(std::move(value)); },
            [this](std::shared_ptr<const desktop::Frame> value) {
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
            [this](char *out, size_t capacity, size_t *length) -> int32_t { return inputs.read(out, capacity, length); },
            [this](uint32_t caps) { viewing.permissions(caps); },
            directDevice ? directDevice->key() : nullptr,
            [this] {
                std::lock_guard lock(mutex);
                return std::exchange(commands, {});
            },
            [this, version](Json value) {
                auto p = new Json(std::move(value));
                if (!PostMessageW(window, eventMessage, version, reinterpret_cast<LPARAM>(p)))
                    delete p;
            },
            [target] { return IsWindowVisible(target) && !IsIconic(target); },
            [this] { return muteAudio.load(); }};
}

void RemoteWindow::startViewer(video::MediaRuntime &media, const std::string &id, uint32_t caps) {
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
    worker = std::thread([this, &media, id, caps, version = *started] {
        try {
            desktop::view(media, site, id, caps, viewerCallbacks(version));
        } catch (const std::exception &e) {
            postStatus(std::string("远程桌面已停止：") + e.what());
        }
        viewing.stop();
        PostMessageW(window, done, version, 0);
    });
}

void RemoteWindow::refresh(bool more) {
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
    worker = std::thread([this, after = more ? nextAfter : std::string(), more] {
        try {
            auto inventory = desktop::inventory(site, after, [this] { return !closing; });
            if (closing) throw Error("cancelled");
            {
                std::lock_guard lock(mutex);
                netgo::remote::mergeInventoryHosts(hosts, inventory, more);
                nextAfter = inventory.value("next_after", "");
                std::stable_sort(hosts.begin(), hosts.end(), [this](const auto &a, const auto &b) {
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

void RemoteWindow::submit(uint64_t token, Json command) {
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

void RemoteWindow::exchangeMenu(bool options) {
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
}
