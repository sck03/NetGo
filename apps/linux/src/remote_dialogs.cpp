#include "remote_dialogs.hpp"
#include "remote_platform_request.hpp"
#include <atomic>
#include <chrono>
#include <memory>
#include <stdexcept>
#include <thread>

namespace netgo::desktop_linux {
namespace {
struct DialogReply {
    std::atomic_bool expired = false;
    GCancellable *cancel = g_cancellable_new();
    ~DialogReply() { g_object_unref(cancel); }
    void stop() { expired = true; g_cancellable_cancel(cancel); }
};
struct ClipboardReply : DialogReply {
    netgo::remote::PlatformRequest<std::string> request;
    explicit ClipboardReply(DialogActive active) : request(std::move(active)) {}
};
struct ConsentReply : DialogReply { std::atomic_bool done = false, allowed = false; unsigned days = 0; };
}

std::string remoteClipboard(WindowProvider window, MainDispatch dispatch, DialogActive active,
                            bool set, const std::string &text) {
    auto reply = std::make_shared<ClipboardReply>(std::move(active));
    if (!reply->request.available()) throw std::runtime_error("remote_command_busy");
    dispatch([reply, window, set, text] {
        if (!reply->request.begin()) return;
        auto clip = gdk_display_get_clipboard(gtk_widget_get_display(GTK_WIDGET(window())));
        if (set) {
            gdk_clipboard_set_text(clip, text.c_str());
            reply->request.finish("");
            return;
        }
        gdk_clipboard_read_text_async(clip, reply->cancel,
            [](GObject *obj, GAsyncResult *result, void *user) {
                std::unique_ptr<std::shared_ptr<ClipboardReply>> reply(
                    static_cast<std::shared_ptr<ClipboardReply> *>(user));
                GError *error = nullptr;
                auto text = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(obj), result, &error);
                std::string value = text ? text : "";
                g_free(text);
                if (error) g_error_free(error);
                (*reply)->request.finish(std::move(value));
            }, new std::shared_ptr<ClipboardReply>(reply));
    });
    auto out = reply->request.wait(std::chrono::seconds(2));
    reply->stop();
    if (!out) throw std::runtime_error("remote_clipboard_timeout");
    if (out->size() > 8192) throw std::runtime_error("remote_clipboard_too_large");
    return std::move(*out);
}

bool requestConsent(WindowProvider window, MainDispatch dispatch, DialogActive active,
                    const std::string &account, uint32_t caps, bool direct, ng_direct_device *device, int64_t *expires) {
    if (expires) *expires = 0;
    if (!active()) return false;
    if (device && ng_direct_device_permits(device, account.c_str(), caps, expires)) return active();
    auto result = std::make_shared<ConsentReply>();
    dispatch([result, window, active, account, caps, direct, device] {
        if (result->expired || !active()) { result->done = true; return; }
        auto text = (direct ? "请核对直连设备码：\n" : "站点账号 ") + account + "\n请求查看屏幕" +
                    std::string((caps & 2) ? "、控制键鼠" : "") +
                    ((caps & 4) ? "、播放本机声音" : "") +
                    ((caps & 8) ? "、读写剪贴板" : "") +
                    ((caps & 16) ? "、上传文件" : "") + ((caps & 32) ? "、下载文件" : "");
        auto dialog = gtk_alert_dialog_new("%s", text.c_str());
        const char *buttons[] = {"拒绝", "允许", nullptr};
        const char *trusted[] = {"拒绝", "仅允许本次", "免确认 1 天", "免确认 7 天", "免确认 30 天", nullptr};
        gtk_alert_dialog_set_buttons(dialog, device ? trusted : buttons);
        gtk_alert_dialog_set_cancel_button(dialog, 0);
        gtk_alert_dialog_set_default_button(dialog, 0);
        gtk_alert_dialog_set_modal(dialog, TRUE);
        gtk_alert_dialog_choose(dialog, window(), result->cancel,
            [](GObject *obj, GAsyncResult *reply, void *user) {
                std::unique_ptr<std::shared_ptr<ConsentReply>> result(
                    static_cast<std::shared_ptr<ConsentReply> *>(user));
                GError *error = nullptr;
                auto choice = gtk_alert_dialog_choose_finish(GTK_ALERT_DIALOG(obj), reply, &error);
                (*result)->days = choice == 2 ? 1 : choice == 3 ? 7 : choice == 4 ? 30 : 0;
                (*result)->allowed = !error && choice >= 1 && choice <= 4 && !(*result)->expired;
                (*result)->done = true;
                if (error) g_error_free(error);
            }, new std::shared_ptr<ConsentReply>(result));
        g_object_unref(dialog);
    });
    auto until = std::chrono::steady_clock::now() + std::chrono::seconds(15);
    while (!result->done && active() && std::chrono::steady_clock::now() < until)
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
    if (result->done && active() && result->allowed) {
        if (device && result->days) {
            if (ng_direct_device_remember(device, account.c_str(), caps, result->days))
                throw std::runtime_error("免确认授权保存失败，已拒绝本次连接；最多保存 12 台设备");
            return ng_direct_device_permits(device, account.c_str(), caps, expires) && active();
        }
        return true;
    }
    result->stop();
    return false;
}
} // namespace netgo::desktop_linux
