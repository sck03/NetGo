#include "remote_bridge.hpp"
#include "audio.hpp"
#include "host_picker.hpp"
#include "remote_viewport.hpp"
#include "client.hpp"
#include "frame_presenter.hpp"
#include "operation_epoch.hpp"
#include "remote_viewer_session.hpp"
#include "control_jobs.hpp"
#include "startup.hpp"
#include "direct_device.hpp"
#include "direct_trust_controls.hpp"
#include "service.hpp"
#include "remote_actions.hpp"
#include "viewer_permissions.hpp"
#include "remote_workspace.hpp"
#include "netgo_remote_client.h"
#include "netgo_remote.h"
#include "netgo_remote_clock.hpp"
#include <gtk/gtk.h>
#include <curl/curl.h>
#include <filesystem>
#include <fstream>
#include <thread>
#include <mutex>
#include "remote_input.hpp"
#include "remote_input_feedback.hpp"
#include "input_mapping.hpp"
#include "remote_dialogs.hpp"
using netgo::desktop_linux::virtualKey;
using netgo::desktop_linux::extendedKey;
#include <algorithm>
#include <csignal>
#include <cstring>
#include <sys/stat.h>
#include <unistd.h>
#include "host_session.hpp"
#include "host.hpp"
#include "remote_files.hpp"
#include "connection_snapshot.hpp"
#include <X11/Xlib.h>

using netgo::desktop_linux::Frame;
using netgo::desktop_linux::Json;
namespace {
struct State {
    GtkApplication *app = nullptr;
    GtkWidget *window = nullptr, *profiles = nullptr, *alias = nullptr, *password = nullptr,
              *notice = nullptr, *hosts = nullptr, *picture = nullptr, *connect = nullptr,
              *remoteButton = nullptr, *hostMore = nullptr;
    std::unique_ptr<netgo::desktop_linux::DirectDevice> directDevice;
    std::shared_ptr<const ng_direct_identity> direct;
    GtkWidget *invitation = nullptr, *bindAddress = nullptr, *mapping = nullptr;
    std::unique_ptr<netgo::desktop_linux::DirectTrustControls> directTrust;
    bool directResumePending = false, directResumeRestart = false;
    gint64 directResumeUntil = 0;
    GtkIMContext *ime = nullptr;
    netgo::desktop_linux::ServiceSupervisor service;
    GtkWidget *internet = nullptr;
    GtkWidget *replace = nullptr;
    netgo::desktop_linux::ViewerPermissions permissions;
    GtkWidget *resources = nullptr;
    std::string root, socket, site;
    Json profileList = Json::array();
    netgo::desktop_linux::HostPicker picker;
    std::atomic_bool alive = true, renderPending = false;
    netgo::remote::ViewerSession viewing;
    std::atomic_bool forgetUnattended = false;
    netgo::desktop_linux::ControlJobs jobs;
    std::thread viewer, cancelJob;
    netgo::desktop_linux::OperationEpoch epoch;
    std::atomic_bool cancelling = false;
    std::mutex mutex;
    std::shared_ptr<const Frame> frame;
    netgo::remote::InputQueue inputs;
    netgo::desktop_linux::RemoteActions remoteActions;
    std::unique_ptr<netgo::desktop_linux::Decoder> decoder;
    ng_remote_client *client = nullptr;
    netgo::desktop_linux::HostSession hostSession;
    GtkWidget *unattended = nullptr, *files = nullptr, *hostNotice = nullptr;
    Json remoteFiles = Json::array();
    bool smoke = false, loadingProfiles = false, controlReady = false;
    bool restoreChecked = false, autoResume = false, suspended = false, resettingStartup = false;
    gint64 nextIdlePoll = 0;
    std::optional<uint64_t> profilesRevision;
    int64_t nextRestore = 0, nextShare = 0;
    unsigned timer = 0;
    ~State() {
        alive = false;
        viewing.stop();
        hostSession.stop();
        hostSession.join();
        jobs.stop();
        if (viewer.joinable())
            viewer.join();
        if (cancelJob.joinable())
            cancelJob.join();
        service.stop();
        if (ime)
            g_object_unref(ime);
    }
};
State *state = nullptr;
template <class F> GCallback callback(F function) { return reinterpret_cast<GCallback>(function); }
void names(GtkWidget *dropdown, const Json &list, const char *field) {
    auto strings = gtk_string_list_new(nullptr);
    for (const auto &item : list)
        gtk_string_list_append(strings, item.at(field).get<std::string>().c_str());
    gtk_drop_down_set_model(GTK_DROP_DOWN(dropdown), G_LIST_MODEL(strings));
    g_object_unref(strings);
    if (!list.empty())
        gtk_drop_down_set_selected(GTK_DROP_DOWN(dropdown), 0);
}
std::string selected(GtkWidget *dropdown, const Json &list, const char *field) {
    auto i = gtk_drop_down_get_selected(GTK_DROP_DOWN(dropdown));
    return i < list.size() ? list[i].at(field).get<std::string>() : std::string();
}
struct MainAction {
    std::function<void()> action;
};
void mainThread(std::function<void()> action) {
    g_main_context_invoke(
        nullptr,
        [](void *p) -> gboolean {
            std::unique_ptr<MainAction> a(static_cast<MainAction *>(p));
            a->action();
            return G_SOURCE_REMOVE;
        },
        new MainAction{std::move(action)});
}
void updateLabel(GtkWidget *widget, const std::string &text) {
    auto label = GTK_LABEL(widget);
    if (text != gtk_label_get_text(label)) gtk_label_set_text(label, text.c_str());
}
void status(std::string text) {
    mainThread([text = std::move(text)] {
        if (state->alive)
            updateLabel(state->notice, text);
    });
}
void hostStatus(std::string text) {
    mainThread([text = std::move(text)] {
        if (state->alive && state->hostNotice)
            updateLabel(state->hostNotice, text);
        if (state->alive && state->direct && !state->hostSession.running())
            gtk_widget_set_sensitive(state->bindAddress, TRUE);
    });
}
Json call(const std::string &method, const std::string &path, const Json &body = nullptr) {
    return netgo::desktop_linux::ipc(state->socket, method, path, body, state->alive);
}
void waitForService() {
    for (int i = 0; i < 100 && state->alive; ++i) {
        try {
            if (state->service.ensure(state->root, state->socket)) {
                call("GET", "/desktop/status");
                return;
            }
        } catch (...) {}
        g_usleep(100000);
    }
    throw std::runtime_error("连接服务暂未就绪，正在自动恢复，请稍后重试");
}
void prepareNetwork() {
    if (netgo::desktop_linux::ensureNetwork()) state->service.restart();
    waitForService();
}
using Work = netgo::desktop_linux::ControlJobs::Work;
Work guarded(Work action) {
    return [action = std::move(action)] {
        try {
            action();
        } catch (const std::exception &e) {
            status(netgo::remote::accessMessage(e.what()));
        }
        if (state->forgetUnattended.exchange(false)) {
            try {
                call("DELETE", "/desktop/unattended");
            } catch (const std::exception &e) {
                state->forgetUnattended = true;
                status(e.what());
            }
        }
    };
}
template<class Prepare> void command(Prepare prepare) {
    if (state->cancelling || !state->jobs.command([&] { return guarded(prepare()); }))
        status("当前操作尚未完成，可随时断开连接");
}
void task(Work action) {
    command([&] { return std::move(action); });
}
void clearRemoteHosts() {
    state->controlReady = false;
    if (state->picker.empty() && state->picker.after().empty()) return;
    state->picker = {};
    gtk_drop_down_set_model(GTK_DROP_DOWN(state->hosts), nullptr);
    gtk_widget_set_sensitive(state->hostMore, FALSE);
}
void refreshRemoteHosts(bool more = false) {
    if (!state->controlReady || state->site.empty() || (more && state->picker.after().empty())) return;
    auto version = state->epoch.current();
    auto site = state->site;
    task([version, site, more, after = more ? state->picker.after() : std::string()] {
        auto result = netgo::remote::inventoryPage([&](const std::string& path) {
            return call("POST", "/desktop/remote/call", {{"site", site}, {"method", "GET"}, {"path", path}, {"body", nullptr}, {"idempotency", ""}});
        }, after);
        mainThread([result = std::move(result), version, site, more] {
            if (!state->alive || !state->controlReady || !state->epoch.matches(version) || state->site != site) return;
            auto dropdown = GTK_DROP_DOWN(state->hosts);
            const auto index = state->picker.merge(result, more, gtk_drop_down_get_selected(dropdown));
            auto labels = gtk_string_list_new(nullptr);
            state->picker.labels([&](const auto &text) { gtk_string_list_append(labels, text.c_str()); });
            gtk_drop_down_set_model(dropdown, G_LIST_MODEL(labels));
            g_object_unref(labels);
            gtk_drop_down_set_selected(dropdown, index ? guint(*index) : GTK_INVALID_LIST_POSITION);
            gtk_widget_set_sensitive(state->hostMore, !state->picker.after().empty());
            if (state->picker.empty()) status(state->picker.after().empty() ? "暂无已授权主机，请确认对方在线并开启共享。" : "本页没有可连接主机，可继续加载更多。");
        });
    });
}
void disconnectNetwork() {
    state->restoreChecked = true;
    state->suspended = true;
    state->epoch.advance();
    clearRemoteHosts();
    if (state->cancelling.exchange(true))
        return;
    if (state->cancelJob.joinable())
        state->cancelJob.join();
    state->cancelJob = std::thread([] {
        try {
            call("POST", "/desktop/disconnect");
            status("已断开");
        } catch (const std::exception &e) {
            status(e.what());
        }
        state->cancelling = false;
    });
}
void queue(Json input) {
    std::lock_guard lock(state->mutex); // Serialize admission with the worker's final clear.
    if (!(state->viewing.capabilities() & NG_REMOTE_INPUT))
        return;
    if (!state->inputs.push(std::move(input))) status("输入队列繁忙或内容超限，请重试");
}
void present(Frame frame) {
    {
        std::lock_guard lock(state->mutex);
        if (!state->viewing.active) return;
        state->frame = std::make_shared<const Frame>(std::move(frame));
    }
    if (state->renderPending.exchange(true))
        return;
    mainThread([] {
        state->renderPending = false;
        if (!state->alive || !state->viewing.active)
            return;
        std::shared_ptr<const Frame> frame;
        {
            std::lock_guard lock(state->mutex);
            frame = state->frame;
        }
        netgo::desktop_linux::presentFrame(GTK_PICTURE(state->picture), std::move(frame));
    });
}
bool point(double x, double y, bool clamp) {
    uint32_t w, h;
    {
        std::lock_guard lock(state->mutex);
        if (!state->frame) return false;
        w = state->frame->width;
        h = state->frame->height;
    }
    auto position = netgo::desktop_linux::framePoint(w, h, gtk_widget_get_width(state->picture),
                                                     gtk_widget_get_height(state->picture), x, y, clamp);
    if (!position) return false;
    queue({{"type", "move"}, {"x", position->x}, {"y", position->y}});
    return true;
}
void clearFiles() {
    state->remoteFiles.clear();
    gtk_drop_down_set_model(GTK_DROP_DOWN(state->files), nullptr);
}
void clearViewer() {
    gtk_window_set_title(GTK_WINDOW(state->window), state->direct ? "NetGo · 独立直连" : "NetGo");
    state->remoteActions.enable(0);
    clearFiles();
    gtk_picture_set_paintable(GTK_PICTURE(state->picture), nullptr);
}
void stopViewer() {
    state->viewing.stop();
    if (state->alive) clearViewer();
    std::lock_guard lock(state->mutex);
    if (state->client)
        ng_remote_client_cancel(state->client);
    state->inputs.clear();
    state->frame.reset();
}
void view(std::string host) {
    if (!state->direct && !state->controlReady) { status("网络尚未就绪，请稍后重试"); return; }
    const auto started = state->viewing.begin();
    if (!started) return;
    if (state->viewer.joinable())
        state->viewer.join();
    gtk_widget_set_sensitive(state->remoteButton, FALSE);
    if (state->direct) gtk_widget_set_sensitive(state->invitation, FALSE);
    auto site = state->site;
    const auto version = *started;
    const auto requested = state->permissions.begin();
    state->viewer = std::thread([host = std::move(host), site, version, requested] {
        struct ViewerContext {
            std::string site;
            uint64_t version;
            std::unique_ptr<netgo::desktop_linux::AudioPlayer> audio;
        };
        ViewerContext bridge{site, version, {}};
        ng_remote_client_options o{};
        o.context = &bridge;
        o.struct_size = sizeof(o);
        o.abi_version = NG_REMOTE_CLIENT_ABI;
        o.site_id = site.c_str();
        o.host_id = host.c_str();
        o.capabilities = requested;
        o.active = [](void *) -> int32_t { return state->alive && state->viewing.active ? 1 : 0; };
        o.control = [](void* p, const char* method, const char* path, const char* body, const char* key,
                       char* output, size_t capacity, size_t* length) -> int32_t {
            return netgo::desktop_linux::remoteControl(state->socket, static_cast<ViewerContext *>(p)->site,
                                                      state->viewing.active, method, path, body, key, output, capacity, length);
        };
        o.sign = [](void *p, const uint8_t *message, size_t size, uint8_t output[64]) -> int32_t {
            try {
                auto result = netgo::desktop_linux::ipc(state->socket,
                    "POST", "/desktop/remote/sign",
                    {{"Site", static_cast<ViewerContext *>(p)->site}, {"Message", netgo::remote::encode64(message, size)}}, state->viewing.active, 4000L);
                auto bytes = netgo::remote::decode64(result.at("signature"), 64);
                if (bytes.size() != 64) throw std::runtime_error("invalid_signature");
                std::copy(bytes.begin(), bytes.end(), output);
                return 0;
            } catch (...) {
                return -1;
            }
        };
        o.input = [](void *, char *output, size_t capacity, size_t *length) -> int32_t {
            return state->inputs.read(output, capacity, length);
        };
        o.format = [](void *p, uint32_t w, uint32_t h, uint32_t fps, uint32_t caps) -> int32_t {
            try {
                if (w > 4096 || h > 2160 || fps > 60)
                    return -1;
                state->decoder = std::make_unique<netgo::desktop_linux::Decoder>();
                auto& playback = static_cast<ViewerContext *>(p)->audio;
                playback.reset();
                if (caps & NG_REMOTE_AUDIO) playback = std::make_unique<netgo::desktop_linux::AudioPlayer>();
                state->viewing.permissions(caps);
                auto version = static_cast<ViewerContext *>(p)->version;
                mainThread([version, caps] {
                    if (!state->alive || !state->viewing.accepts(version)) return;
                    if (!(caps & NG_REMOTE_DOWNLOAD)) clearFiles();
                    state->remoteActions.enable(caps);
                });
                return 0;
            } catch (...) {
                return -1;
            }
        };
        o.video = [](void *, const uint8_t *bytes, size_t size, int64_t) -> int32_t {
            try {
                state->decoder->decode(bytes, size, present);
                return 0;
            } catch (...) {
                return -1;
            }
        };
        o.audio = [](void *p, const uint8_t* bytes, size_t size) -> int32_t {
            auto& playback = static_cast<ViewerContext *>(p)->audio;
            if (!playback) return -1;
            const bool wasAvailable = playback->available();
            if (!playback->push(bytes, size)) return -1;
            if (wasAvailable && !playback->available()) status("音频设备不可用，继续显示画面");
            return 0;
        };
        o.event = [](void *p, const char *text) {
            try {
                auto e = Json::parse(text);
                auto version = static_cast<ViewerContext *>(p)->version;
                mainThread([e = std::move(e), version] {
                    if (!state->alive || !state->viewing.accepts(version))
                        return;
                    if (e.contains("error")) {
                        if (e.value("action", "") == "input") {
                            status(netgo::remote::input_feedback(e.at("error").get<std::string>()));
                            return;
                        }
                        status("操作失败：" + e.at("error").get<std::string>());
                        return;
                    }
                    if (e.value("action", "") == "video.stats") {
                        auto title = "NetGo · " + e.at("summary").get<std::string>();
                        gtk_window_set_title(GTK_WINDOW(state->window), title.c_str());
                    } else if (e.value("action", "") == "clipboard.get") {
                        if (!(state->viewing.capabilities() & NG_REMOTE_CLIPBOARD)) return;
                        auto text = e.at("text").get<std::string>();
                        gdk_clipboard_set_text(
                            gdk_display_get_clipboard(gtk_widget_get_display(state->window)), text.c_str());
                        status("已复制远端剪贴板");
                    } else if (e.contains("files")) {
                        if (!(state->viewing.capabilities() & NG_REMOTE_DOWNLOAD)) return;
                        state->remoteFiles = e.at("files");
                        names(state->files, state->remoteFiles, "name");
                    } else if (e.contains("bytes"))
                        status("传输字节：" + e.at("bytes").dump() + " / " + e.at("size").dump());
                });
            } catch (...) {
            }
        };
        o.status = [](void *p, const char *code) {
            const auto& playback = static_cast<ViewerContext *>(p)->audio;
            auto text = netgo::remote::accessMessage(code);
            if (std::string_view(code) == "remote_connected" && playback && !playback->available()) text += "（声音不可用）";
            status(text);
        };
        ng_remote_client *client = nullptr;
        const auto result = state->direct
            ? ng_direct_client_create(&o, state->direct.get(), host.c_str(), &client)
            : ng_remote_client_create(&o, &client);
        if (result == 0) {
            {
                std::lock_guard lock(state->mutex);
                state->client = client;
                if (!state->viewing.active)
                    ng_remote_client_cancel(client);
            }
            ng_remote_client_run(client);
            {
                std::lock_guard lock(state->mutex);
                state->client = nullptr;
            }
            ng_remote_client_destroy(client);
        } else
            status(netgo::remote::accessMessage(state->direct ? "remote_invalid_invitation" : "remote_client_failed"));
        state->decoder.reset();
        state->viewing.stop();
        {
            std::lock_guard lock(state->mutex);
            state->inputs.clear();
            state->frame = {};
        }
        mainThread([version] {
            if (state->viewing.finish(version) && state->alive) {
                clearViewer();
                state->permissions.finish();
                if (state->direct) gtk_widget_set_sensitive(state->invitation, TRUE);
                gtk_widget_set_sensitive(state->remoteButton, TRUE);
            }
        });
    });
}
void submit(uint64_t version, const Json &value) {
    std::lock_guard lock(state->mutex);
    if (!state->alive || !state->viewing.accepts(version)) return;
    if (state->client) {
        auto text = value.dump();
        if (ng_remote_client_command(state->client, text.data(), text.size()) != 0)
            status("操作队列已满或权限不足");
    } else { status("操作尚未提交，远程连接不可用"); }
}
using netgo::desktop_linux::configureStartup;
void shareDesktop() {
    if (!state->direct && !state->controlReady) { status("网络尚未就绪，请稍后重试"); return; }
    const auto epoch = state->epoch.current();
    const bool unattended = !state->direct && gtk_check_button_get_active(GTK_CHECK_BUTTON(state->unattended));
    const char *address = state->direct ? gtk_editable_get_text(GTK_EDITABLE(state->bindAddress)) : "";
    if (state->direct) {
        if (!state->directDevice->desktopAvailable()) {
            hostStatus("当前用户桌面未就绪或已锁屏，禁止共享；无法读取桌面状态时也不会共享"); return;
        }
        char text[NG_DIRECT_INVITATION_SIZE]{};
        if (ng_direct_make_invitation(state->direct.get(), address, NG_DIRECT_PORT, nullptr, text, sizeof(text))) {
            hostStatus("请输入本机可达的 IPv4 或 IPv6 地址");
            return;
        }
    }
    try {
        netgo::desktop_linux::HostSession::Callbacks callbacks;
        callbacks.window = [] { return GTK_WINDOW(state->window); };
        callbacks.dispatch = mainThread; callbacks.status = hostStatus;
        callbacks.permissionBlocked = [epoch] { mainThread([epoch] {
                     if (state->alive && state->epoch.matches(epoch)) state->suspended = true;
                 }); };
        callbacks.direct = state->direct.get(); callbacks.bindAddress = address;
        if (state->directDevice) {
            callbacks.directDevice = state->directDevice->policy();
            callbacks.desktopAvailable = [] { return state->alive && state->directDevice->desktopAvailable(); };
            callbacks.portalRestore = !state->directDevice->snapshot().value("resume", "").empty();
        }
        callbacks.finished = [] { mainThread([] {
                     if (state->alive && state->direct && !state->hostSession.running())
                         gtk_widget_set_sensitive(state->bindAddress, TRUE);
                 }); };
        if (state->hostSession.start(state->site, state->socket, state->root, unattended, std::move(callbacks))) {
            state->suspended = false;
            if (state->direct) gtk_widget_set_sensitive(state->bindAddress, FALSE);
        }
    } catch (const std::exception& e) { status(e.what()); }
}
void stopRemote() {
    stopViewer();
    state->hostSession.stop();
}
struct TransferChoice { uint64_t token; std::string name; };
void transferChosen(GObject *obj, GAsyncResult *result, void *data) {
    std::unique_ptr<TransferChoice> choice(static_cast<TransferChoice *>(data));
    const auto &[token, name] = *choice;
    GError *error = nullptr;
    auto file = name.empty() ? gtk_file_dialog_open_finish(GTK_FILE_DIALOG(obj), result, &error)
                              : gtk_file_dialog_save_finish(GTK_FILE_DIALOG(obj), result, &error);
    if (file) {
        auto p = state->alive && state->viewing.acceptsTransfer(token) ? g_file_get_path(file) : nullptr;
        if (p) {
            auto local = std::filesystem::path(p);
            std::error_code pathError;
            const bool exists = !name.empty() && std::filesystem::exists(local, pathError);
            if (exists || pathError) status("请为下载选择新的文件名；下载不会覆盖原文件");
            else submit(state->viewing.current(), {{"action", name.empty() ? "upload" : "download"},
                                                   {"name", name.empty() ? local.filename().string() : name},
                                                   {"path", p}});
            g_free(p);
        }
        g_object_unref(file);
    }
    if (error)
        g_error_free(error);
}
void applyProfiles(Json profiles) {
    if (!state->alive) return;
    auto previous = selected(state->profiles, state->profileList, "ID");
    state->loadingProfiles = true;
    state->profileList = std::move(profiles);
    names(state->profiles, state->profileList, "Name");
    for (size_t i = 0; i < state->profileList.size(); ++i)
        if (state->profileList[i].value("ID", "") == previous)
            gtk_drop_down_set_selected(GTK_DROP_DOWN(state->profiles), unsigned(i));
    state->loadingProfiles = false;
}
void refresh() {
    task([] {
        waitForService();
        auto profiles = call("GET", "/desktop/profiles");
        mainThread([profiles = std::move(profiles)]() mutable { applyProfiles(std::move(profiles)); });
    });
}
void chooseProfile(GObject *dialog, GAsyncResult *result, void *) {
    GError *error = nullptr;
    auto file = gtk_file_dialog_open_finish(GTK_FILE_DIALOG(dialog), result, &error);
    if (!file) {
        if (error)
            g_error_free(error);
        return;
    }
    auto path = g_file_get_path(file);
    std::string name = path ? path : "";
    g_free(path);
    g_object_unref(file);
    task([name] {
        std::ifstream input(name, std::ios::binary);
        if (!input || std::filesystem::file_size(name) > 1048576)
            throw std::runtime_error("invalid_site_profile");
        Json profile;
        input >> profile;
        bool changed = false;
        for (const auto &old : call("GET", "/desktop/profiles"))
            if (old.at("ID") == profile.at("ID") && (old.value("Origin", "") != profile.value("Origin", "") ||
                                                     old.value("CA", "") != profile.value("CA", "")))
                changed = true;
        if (!changed) {
            call("POST", "/desktop/import", profile);
            status("站点已导入");
            return;
        }
        mainThread([profile = std::move(profile)] {
            if (!state->alive)
                return;
            auto dialog =
                gtk_alert_dialog_new("文件更改了站点地址或证书。请确认它来自你的服务器管理员后继续。");
            const char *buttons[] = {"取消", "确认导入", nullptr};
            gtk_alert_dialog_set_buttons(dialog, buttons);
            gtk_alert_dialog_set_cancel_button(dialog, 0);
            gtk_alert_dialog_choose(
                dialog, GTK_WINDOW(state->window), nullptr,
                [](GObject *object, GAsyncResult *result, void *context) {
                    std::unique_ptr<Json> value(static_cast<Json *>(context));
                    GError *error = nullptr;
                    auto selected = gtk_alert_dialog_choose_finish(GTK_ALERT_DIALOG(object), result, &error);
                    if (error) {
                        g_error_free(error);
                        return;
                    }
                    if (selected == 1)
                        task([profile = std::move(*value)] {
                            call("POST", "/desktop/import-trusted", profile);
                            status("站点已导入");
                        });
                },
                new Json(std::move(profile)));
            g_object_unref(dialog);
        });
    });
}
GtkWidget *siteControls(GtkWidget *box) {
    auto row = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_box_append(GTK_BOX(box), row);
    state->profiles = gtk_drop_down_new(nullptr, nullptr);
    gtk_widget_set_hexpand(state->profiles, TRUE);
    gtk_box_append(GTK_BOX(row), state->profiles);
    auto import = gtk_button_new_with_label("导入站点…");
    gtk_box_append(GTK_BOX(row), import);
    g_signal_connect(import, "clicked", callback(+[](GtkButton *, void *) {
                         auto dialog = gtk_file_dialog_new();
                         gtk_file_dialog_set_title(dialog, "导入 NetGo 站点");
                         gtk_file_dialog_open(dialog, GTK_WINDOW(state->window), nullptr, chooseProfile,
                                              nullptr);
                         g_object_unref(dialog);
                     }),
                     nullptr);
    auto refreshButton = gtk_button_new_with_label("刷新");
    gtk_box_append(GTK_BOX(row), refreshButton);
    g_signal_connect(refreshButton, "clicked", callback(+[](GtkButton *, void *) { refresh(); }), nullptr);
    row = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_box_append(GTK_BOX(box), row);
    state->alias = gtk_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(state->alias), "账号");
    gtk_box_append(GTK_BOX(row), state->alias);
    state->password = gtk_password_entry_new();
    gtk_box_append(GTK_BOX(row), state->password);
    state->replace = gtk_check_button_new_with_label("替换此账号的其他连接");
    gtk_box_append(GTK_BOX(box), state->replace);
    state->internet = netgo::desktop_linux::RemoteWorkspace::wrappedCheckButton("通过旁路由访问互联网（需要账号授权）");
    gtk_box_append(GTK_BOX(box), state->internet);
    state->connect = gtk_button_new_with_label("连接网络");
    gtk_box_append(GTK_BOX(row), state->connect);
    g_signal_connect(
        state->connect, "clicked", callback(+[](GtkButton *, void *) {
            auto id = selected(state->profiles, state->profileList, "ID");
            if (id.empty()) {
                status("请先导入并选择站点");
                return;
            }
            if (state->viewing.active || state->hostSession.running()) {
                status("请先结束观看和本机共享");
                return;
            }
            command([&] {
                if (state->site != id) clearRemoteHosts();
                state->site = id;
                state->restoreChecked = true;
                Json request = {
                    {"Site", state->site},
                    {"Alias", gtk_editable_get_text(GTK_EDITABLE(state->alias))},
                    {"Password", gtk_editable_get_text(GTK_EDITABLE(state->password))},
                    {"Replace", bool(gtk_check_button_get_active(GTK_CHECK_BUTTON(state->replace)))},
                    {"Internet", bool(gtk_check_button_get_active(GTK_CHECK_BUTTON(state->internet)))},
                    {"Remember", bool(gtk_check_button_get_active(GTK_CHECK_BUTTON(state->unattended)))}};
                state->autoResume = request.at("Remember");
                state->suspended = false;
                gtk_editable_set_text(GTK_EDITABLE(state->password), "");
                auto version = state->epoch.advance();
                return [request = std::move(request), version] {
                    if (!state->epoch.matches(version)) return;
                    prepareNetwork();
                    if (!state->epoch.matches(version))
                        return;
                    call("POST", "/desktop/connect", request);
                    if (!state->epoch.matches(version))
                        call("POST", "/desktop/disconnect");
                };
            });
        }),
        nullptr);
    auto disconnect = gtk_button_new_with_label("断开网络");
    gtk_box_append(GTK_BOX(row), disconnect);
    g_signal_connect(disconnect, "clicked", callback(+[](GtkButton *, void *) {
                         stopRemote();
                         disconnectNetwork();
                     }),
                     nullptr);
    state->resources = gtk_label_new("");
    gtk_label_set_wrap(GTK_LABEL(state->resources), TRUE);
    gtk_box_append(GTK_BOX(box), state->resources);
    state->notice = gtk_label_new("导入站点后使用已有账号连接");
    gtk_label_set_xalign(GTK_LABEL(state->notice), 0);
    gtk_box_append(GTK_BOX(box), state->notice);
    row = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_box_append(GTK_BOX(box), row);
    state->hosts = gtk_drop_down_new(nullptr, nullptr);
    gtk_widget_set_hexpand(state->hosts, TRUE);
    gtk_box_append(GTK_BOX(row), state->hosts);
    auto hosts = gtk_button_new_with_label("更新远程主机");
    gtk_box_append(GTK_BOX(row), hosts);
    g_signal_connect(hosts, "clicked", callback(+[](GtkButton *, void *) {
                         refreshRemoteHosts();
                     }),
                     nullptr);
    state->hostMore = gtk_button_new_with_label("加载更多");
    gtk_widget_set_sensitive(state->hostMore, FALSE);
    gtk_box_append(GTK_BOX(row), state->hostMore);
    g_signal_connect(state->hostMore, "clicked", callback(+[](GtkButton *, void *) { refreshRemoteHosts(true); }), nullptr);
    g_signal_connect(state->profiles, "notify::selected", callback(+[](GObject *, GParamSpec *, void *) {
                         if (state->loadingProfiles || state->site.empty())
                             return;
                         auto id = selected(state->profiles, state->profileList, "ID");
                         if (id != state->site) {
                             stopRemote();
                             disconnectNetwork();
                             state->site.clear();
                             gtk_label_set_text(GTK_LABEL(state->resources), "");
                         }
                     }),
                     nullptr);
    return row;
}
void startupControls(GtkWidget *row) {
    state->unattended =
        netgo::desktop_linux::RemoteWorkspace::wrappedCheckButton("无人值守：保存登录凭据并在系统登录后恢复（连接前勾选）");
    gtk_box_append(GTK_BOX(row), state->unattended);
    g_signal_connect(state->unattended, "toggled", callback(+[](GtkCheckButton *button, void *) {
                         if (state->resettingStartup) return;
                         state->restoreChecked = true;
                         bool enabled = gtk_check_button_get_active(button);
                         if (enabled && !state->autoResume && (state->controlReady || !state->jobs.idle())) {
                             state->resettingStartup = true;
                             gtk_check_button_set_active(button, FALSE);
                             state->resettingStartup = false;
                             status("请先断开网络，再勾选无人值守并重新连接，以保存恢复凭据");
                             return;
                         }
                         try {
                             configureStartup(enabled);
                         } catch (const std::exception &e) {
                             status(e.what());
                             if (enabled) {
                                 state->resettingStartup = true;
                                 gtk_check_button_set_active(button, FALSE);
                                 state->resettingStartup = false;
                                 state->autoResume = false;
                                 state->suspended = true;
                                 return;
                             }
                         }
                         state->autoResume = enabled;
                         state->suspended = !enabled;
                         if (!enabled) {
                             state->hostSession.stop();
                             state->forgetUnattended = true;
                             if (state->jobs.idle())
                                 task([] {});
                         }
                     }),
                     nullptr);
}
GtkWidget *directControls(GtkWidget *box) {
    const auto code = std::string("本机设备码：") + ng_direct_public_code(state->direct.get());
    auto label = gtk_label_new(code.c_str());
    gtk_label_set_selectable(GTK_LABEL(label), TRUE);
    gtk_label_set_wrap(GTK_LABEL(label), TRUE);
    gtk_label_set_max_width_chars(GTK_LABEL(label), 34);
    gtk_box_append(GTK_BOX(box), label);
    state->notice = gtk_label_new("无需登录。请通过可信渠道交换邀请并核对设备码。关闭窗口即停止共享。");
    gtk_box_append(GTK_BOX(box), state->notice);
    auto row = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_box_append(GTK_BOX(box), row);
    state->invitation = gtk_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(state->invitation), "粘贴对方的 NGD1 邀请");
    gtk_entry_set_max_length(GTK_ENTRY(state->invitation), NG_DIRECT_INVITATION_SIZE - 1);
    gtk_widget_set_hexpand(state->invitation, TRUE);
    gtk_box_append(GTK_BOX(row), state->invitation);
    return row;
}
void directSharingControls(GtkWidget *row) {
    state->bindAddress = gtk_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(state->bindAddress), "本机 IP 地址");
    gtk_widget_set_hexpand(state->bindAddress, TRUE);
    gtk_box_append(GTK_BOX(row), state->bindAddress);
    state->mapping = gtk_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(state->mapping), "对外 IP@端口（可选）");
    gtk_entry_set_max_length(GTK_ENTRY(state->mapping), 52);
    gtk_widget_set_tooltip_text(state->mapping, "仅用于已配置的 TCP 转发；不会更改监听地址或网络设置");
    gtk_widget_set_hexpand(state->mapping, TRUE);
    gtk_box_append(GTK_BOX(row), state->mapping);
    auto copy = gtk_button_new_with_label("复制邀请");
    gtk_box_append(GTK_BOX(row), copy);
    g_signal_connect(copy, "clicked", callback(+[](GtkButton *, void *) {
        const auto *address = gtk_editable_get_text(GTK_EDITABLE(state->bindAddress));
        char invitation[NG_DIRECT_INVITATION_SIZE]{};
        const auto *mapping = gtk_editable_get_text(GTK_EDITABLE(state->mapping));
        if (ng_direct_make_invitation(state->direct.get(), address, NG_DIRECT_PORT, mapping, invitation, sizeof(invitation))) {
            status("请检查本机 IP 和可选的对外地址（数字 IP@端口）");
            return;
        }
        gdk_clipboard_set_text(gtk_widget_get_clipboard(state->window), invitation);
        status("已复制邀请。只有已授权且权限未超出的设备可免确认，其余连接需本机确认。");
    }), nullptr);
}
void refreshDirectGrants() {
    if (state->directTrust) state->directTrust->refresh();
}
void directTrustControls(GtkWidget *box) {
    state->directTrust = std::make_unique<netgo::desktop_linux::DirectTrustControls>(*state->directDevice,
        GTK_WINDOW(state->window), box, [] { return std::pair<std::string,std::string>{
            gtk_editable_get_text(GTK_EDITABLE(state->bindAddress)),gtk_editable_get_text(GTK_EDITABLE(state->mapping))}; },
        [] {state->directResumePending=false;state->directResumeRestart=false;state->hostSession.stop();},
        [](bool enabled) {state->directResumePending=false;state->directResumeRestart=false;
            if(enabled && state->hostSession.running()){state->directResumeRestart=true;state->hostSession.stop();}},hostStatus);
}
void invitationChanged(GtkEditable *entry, void *) {
    if (!state->alive || !gtk_widget_get_sensitive(state->invitation)) return;
    const char *invitation = gtk_editable_get_text(entry);
    char address[NG_DIRECT_INVITATION_SIZE]{};
    const bool valid = *invitation && !ng_direct_invitation_address(state->direct.get(), invitation, address, sizeof(address));
    state->permissions.reset();
    state->permissions.setEnabled(valid);
    gtk_widget_set_sensitive(state->remoteButton, valid);
    if (valid) status(std::string("目标地址：") + address + "；默认仅观看，可另选本次权限。");
    else status(*invitation ? "邀请无效，请粘贴另一台设备的完整邀请。" : "请粘贴对方的直连邀请。");
}
void activate(GtkApplication *app, void *) {
    // GtkApplication emits activate again when a second launcher forwards its
    // request. Keep the existing widgets, workers and single polling source.
    if (!state->alive) return;
    if (state->window) {
        gtk_window_present(GTK_WINDOW(state->window));
        return;
    }
    state->app = app;
    state->window = gtk_application_window_new(app);
    gtk_window_set_title(GTK_WINDOW(state->window), state->direct ? "NetGo · 独立直连" : "NetGo");
    gtk_window_set_default_size(GTK_WINDOW(state->window), 1080, 700);
    netgo::desktop_linux::RemoteWorkspace workspace(GTK_WINDOW(state->window), bool(state->direct));
    auto box = workspace.sidebar;
    netgo::desktop_linux::RemoteWorkspace::section(box, "连接远程设备");
    auto row = state->direct ? directControls(box) : siteControls(box);
    state->permissions.append(row);
    state->remoteButton = gtk_button_new_with_label("打开远程桌面");
    gtk_box_append(GTK_BOX(row), state->remoteButton);
    gtk_widget_add_css_class(state->remoteButton, "suggested-action");
    workspace.status(state->notice);
    if (state->direct) {
        gtk_widget_set_sensitive(state->remoteButton, FALSE);
        state->permissions.setEnabled(false);
        g_signal_connect(state->invitation, "changed", callback(invitationChanged), nullptr);
    } else {
        g_signal_connect(state->hosts, "notify::selected", callback(+[](GObject *, GParamSpec *, void *) { state->permissions.reset(); }), nullptr);
    }
    g_signal_connect(state->remoteButton, "clicked", callback(+[](GtkButton *, void *) {
                         if (state->direct) {
                             view(gtk_editable_get_text(GTK_EDITABLE(state->invitation)));
                             return;
                         }
                         auto id = state->picker.target(gtk_drop_down_get_selected(GTK_DROP_DOWN(state->hosts)));
                         if (!id.empty()) view(id);
                         else status("请选择一台可连接的主机");
                     }),
                     nullptr);
    netgo::desktop_linux::RemoteWorkspace::section(box, "共享此电脑");
    row = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_box_append(GTK_BOX(box), row);
    if (state->direct) directSharingControls(row);
    else startupControls(row);
    if (state->direct) directTrustControls(box);
    auto hostScope = gtk_label_new("共享已登录的用户桌面；系统权限变化时可能需要本机确认");
    gtk_label_set_wrap(GTK_LABEL(hostScope), TRUE);
    gtk_box_append(GTK_BOX(box), hostScope);
    state->hostNotice = gtk_label_new("本机共享尚未开启");
    gtk_label_set_wrap(GTK_LABEL(state->hostNotice), TRUE);
    gtk_box_append(GTK_BOX(box), state->hostNotice);
    auto stopShare = gtk_button_new_with_label("停止本机共享");
    gtk_box_append(GTK_BOX(row), stopShare);
    gtk_widget_add_css_class(stopShare, "destructive-action");
    g_signal_connect(stopShare, "clicked", callback(+[](GtkButton *, void *) {
                         state->suspended = true;
                         state->directResumePending = false;
                         state->directResumeRestart = false;
                         if (state->directDevice) {
                             const auto result = ng_direct_device_set_resume(state->directDevice->policy(), "", "");
                             refreshDirectGrants();
                             if (result) hostStatus("共享已停止，但关闭登录恢复保存失败；请重试");
                         }
                         state->hostSession.stop();
                         hostStatus("正在停止本机共享");
                     }), nullptr);
    auto share = gtk_button_new_with_label("共享此电脑");
    gtk_box_append(GTK_BOX(row), share);
    g_signal_connect(share, "clicked", callback(+[](GtkButton *, void *) { shareDesktop(); }), nullptr);
    row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(box), row);
    const char *profiles[] = {"共享画质 · 默认", "省流 15 FPS", "均衡 30 FPS", "清晰 30 FPS", "流畅 60 FPS", nullptr};
    auto quality = gtk_drop_down_new_from_strings(profiles);
    gtk_widget_set_tooltip_text(quality, "下次对方连接时生效");
    gtk_box_append(GTK_BOX(row), quality);
    g_signal_connect(quality, "notify::selected", callback(+[](GObject *object, GParamSpec *, void *) {
        netgo::desktop_linux::nextHostQuality.store(gtk_drop_down_get_selected(GTK_DROP_DOWN(object)));
    }), nullptr);
    auto clipSend = gtk_button_new_with_label("发送剪贴板");
    row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(workspace.tools), row);
    gtk_box_append(GTK_BOX(row), clipSend);
    state->remoteActions.add(clipSend, NG_REMOTE_CLIPBOARD);
    g_signal_connect(clipSend, "clicked", callback(+[](GtkButton *, void *) {
                         task([version = state->viewing.current()] {
                             auto text = netgo::desktop_linux::remoteClipboard(
                                 [] { return GTK_WINDOW(state->window); }, mainThread,
                                 [version] { return state->alive && state->viewing.accepts(version) &&
                                                     (state->viewing.capabilities() & NG_REMOTE_CLIPBOARD); }, false, "");
                             submit(version, {{"action", "clipboard.set"}, {"text", text}});
                         });
                     }),
                     nullptr);
    auto clipGet = gtk_button_new_with_label("获取剪贴板");
    gtk_box_append(GTK_BOX(row), clipGet);
    state->remoteActions.add(clipGet, NG_REMOTE_CLIPBOARD);
    g_signal_connect(clipGet, "clicked",
                     callback(+[](GtkButton *, void *) { submit(state->viewing.current(), {{"action", "clipboard.get"}}); }), nullptr);
    row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(workspace.tools), row);
    auto upload = gtk_button_new_with_label("上传文件");
    gtk_box_append(GTK_BOX(row), upload);
    state->remoteActions.add(upload, NG_REMOTE_UPLOAD);
    g_signal_connect(upload, "clicked", callback(+[](GtkButton *, void *) {
                         auto d = gtk_file_dialog_new();
                         gtk_file_dialog_open(d, GTK_WINDOW(state->window), nullptr, transferChosen,
                                              new TransferChoice{state->viewing.transfer(), {}});
                         g_object_unref(d);
                     }),
                     nullptr);
    state->files = gtk_drop_down_new(nullptr, nullptr);
    gtk_box_append(GTK_BOX(row), state->files);
    auto files = gtk_button_new_with_label("刷新文件");
    gtk_box_append(GTK_BOX(row), files);
    state->remoteActions.add(files, NG_REMOTE_DOWNLOAD);
    g_signal_connect(files, "clicked",
                     callback(+[](GtkButton *, void *) { submit(state->viewing.current(), {{"action", "file.list"}}); }), nullptr);
    auto download = gtk_button_new_with_label("下载选中文件");
    gtk_box_append(GTK_BOX(row), download);
    state->remoteActions.add(download, NG_REMOTE_DOWNLOAD);
    g_signal_connect(download, "clicked", callback(+[](GtkButton *, void *) {
                         auto name = selected(state->files, state->remoteFiles, "name");
                         if (name.empty())
                             return;
                         auto d = gtk_file_dialog_new();
                         gtk_file_dialog_set_initial_name(d, name.c_str());
                         gtk_file_dialog_set_title(d, "保存下载（请使用新的文件名）");
                         gtk_file_dialog_save(d, GTK_WINDOW(state->window), nullptr, transferChosen,
                                              new TransferChoice{state->viewing.transfer(), std::move(name)});
                         g_object_unref(d);
                     }),
                     nullptr);
    auto cancel = gtk_button_new_with_label("取消传输");
    gtk_box_append(GTK_BOX(row), cancel);
    state->remoteActions.add(cancel, NG_REMOTE_VIEW);
    g_signal_connect(cancel, "clicked", callback(+[](GtkButton *, void *) {
                         state->viewing.cancelTransfers();
                         submit(state->viewing.current(), {{"action", "cancel"}});
                     }), nullptr);
    auto stop = gtk_button_new_with_label("结束观看");
    gtk_box_append(GTK_BOX(workspace.toolbar), stop);
    gtk_widget_add_css_class(stop, "destructive-action");
    g_signal_connect(stop, "clicked", callback(+[](GtkButton *, void *) {
                         stopViewer();
                     }),
                     nullptr);
    state->picture = gtk_picture_new();
    gtk_widget_set_vexpand(state->picture, TRUE);
    gtk_picture_set_content_fit(GTK_PICTURE(state->picture), GTK_CONTENT_FIT_CONTAIN);
    gtk_widget_set_focusable(state->picture, TRUE);
    workspace.picture(state->picture);
    auto motion = gtk_event_controller_motion_new();
    g_signal_connect(motion, "motion", callback(+[](GtkEventControllerMotion *, double x, double y, void *) {
                         point(x, y, false);
                     }),
                     nullptr);
    gtk_widget_add_controller(state->picture, motion);
    auto click = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(click), 0);
    g_signal_connect(click, "pressed", callback(+[](GtkGestureClick *g, int, double x, double y, void *) {
                         auto button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
                         if (point(x, y, false) && button <= 3) {
                             gtk_widget_grab_focus(state->picture);
                             queue({{"type", "button"},
                                    {"button", button == 2   ? 3
                                               : button == 3 ? 2
                                                             : 1},
                                    {"down", true}});
                         }
                     }),
                     nullptr);
    g_signal_connect(click, "released", callback(+[](GtkGestureClick *g, int, double x, double y, void *) {
                         point(x, y, true);
                         auto button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
                         if (button <= 3)
                             queue({{"type", "button"},
                                    {"button", button == 2   ? 3
                                               : button == 3 ? 2
                                                             : 1},
                                    {"down", false}});
                     }),
                     nullptr);
    g_signal_connect(
        click, "cancel",
        callback(+[](GtkGesture *, GdkEventSequence *, void *) { queue({{"type", "release"}}); }), nullptr);
    gtk_widget_add_controller(state->picture, GTK_EVENT_CONTROLLER(click));
    auto scroll = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_BOTH_AXES);
    g_signal_connect(scroll, "scroll",
                     callback(+[](GtkEventControllerScroll *, double x, double y, void *) -> gboolean {
                         if (y)
                             queue({{"type", "wheel"},
                                    {"delta", int(std::clamp(-y * 120, -1200.0, 1200.0))},
                                    {"horizontal", false}});
                         if (x)
                             queue({{"type", "wheel"},
                                    {"delta", int(std::clamp(x * 120, -1200.0, 1200.0))},
                                    {"horizontal", true}});
                         return TRUE;
                     }),
                     nullptr);
    gtk_widget_add_controller(state->picture, scroll);
    state->ime = gtk_im_multicontext_new();
    gtk_im_context_set_client_widget(state->ime, state->picture);
    g_signal_connect(state->ime, "commit", callback(+[](GtkIMContext *, const char *text, void *) {
                         if (text && std::strlen(text) <= 8192)
                             queue({{"type", "text"}, {"text", text}});
                     }),
                     nullptr);
    auto keys = gtk_event_controller_key_new();
    g_signal_connect(
        keys, "key-pressed",
        callback(+[](GtkEventControllerKey *c, guint key, guint, GdkModifierType mods, void *) -> gboolean {
            if (!(mods & (GDK_CONTROL_MASK | GDK_ALT_MASK)) &&
                gtk_im_context_filter_keypress(
                    state->ime, gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c))))
                return TRUE;
            auto code = virtualKey(key);
            if (code)
                queue({{"type", "key"},
                       {"code", code},
                       {"extended", extendedKey(key)},
                       {"down", true}});
            return TRUE;
        }),
        nullptr);
    g_signal_connect(keys, "key-released",
                     callback(+[](GtkEventControllerKey *, guint key, guint, GdkModifierType, void *) {
                         auto code = virtualKey(key);
                         if (code)
                             queue({{"type", "key"},
                                    {"code", code},
                                    {"extended", extendedKey(key)},
                                    {"down", false}});
                     }),
                     nullptr);
    gtk_widget_add_controller(state->picture, keys);
    auto focus = gtk_event_controller_focus_new();
    g_signal_connect(
        focus, "enter",
        callback(+[](GtkEventControllerFocus *, void *) { gtk_im_context_focus_in(state->ime); }), nullptr);
    g_signal_connect(focus, "leave", callback(+[](GtkEventControllerFocus *, void *) {
                         gtk_im_context_focus_out(state->ime);
                         queue({{"type", "release"}});
                     }),
                     nullptr);
    gtk_widget_add_controller(state->picture, focus);
    g_signal_connect(state->window, "close-request", callback(+[](GtkWindow *, void *) -> gboolean {
                         if (state->autoResume && !state->suspended && !state->smoke) {
                             stopViewer(); // Keep sharing, but do not decode an invisible viewer.
                             gtk_widget_set_visible(state->window, FALSE);
                             return TRUE; // Reopening the launcher presents this same application.
                         }
                         stopRemote();
                         state->alive = false;
                         if (state->timer) {
                             g_source_remove(state->timer);
                             state->timer = 0;
                         }
                         return FALSE;
                     }),
                     nullptr);
    gtk_window_present(GTK_WINDOW(state->window));
    if (state->smoke) {
        g_timeout_add(
            1000,
            [](void *) -> gboolean {
                g_application_quit(G_APPLICATION(state->app));
                return G_SOURCE_REMOVE;
            },
            nullptr);
        return;
    }
    if (state->direct) {
        const auto saved = state->directDevice->snapshot();
        if (state->directResumePending && !saved.value("resume", "").empty()) {
            gtk_editable_set_text(GTK_EDITABLE(state->bindAddress), saved.at("resume").get<std::string>().c_str());
            gtk_editable_set_text(GTK_EDITABLE(state->mapping), saved.at("mapping").get<std::string>().c_str());
            state->directResumeUntil = gint64(netgo::remote::monotonic_time_ms()*1000) + 60 * G_USEC_PER_SEC;
        } else state->directResumePending = false;
        state->timer = g_timeout_add(1000, [](void *) -> gboolean {
            if (!state->alive) { state->timer = 0; return G_SOURCE_REMOVE; }
            const auto expired = ng_direct_device_expire(state->directDevice->policy());
            if (expired < 0) { state->directResumePending = false; state->hostSession.stop(); hostStatus("授权到期保存失败，共享已停止"); }
            refreshDirectGrants();
            if (state->directResumeRestart && !state->hostSession.running()) {
                state->directResumeRestart = false;
                const auto saved = state->directDevice->snapshot();
                if (!saved.value("resume", "").empty() && state->directDevice->desktopAvailable() &&
                    netgo::desktop_linux::DirectDevice::addressAvailable(saved.at("resume").get<std::string>())) shareDesktop();
                else hostStatus("登录恢复已保存，当前桌面或原 IP 未就绪，请手动重新开启共享");
            }
            if (state->hostSession.running() && !state->directDevice->desktopAvailable()) {
                state->hostSession.stop(); state->directResumePending = false; hostStatus("桌面锁屏或会话断开，共享已停止；请手动重新开启");
            }
            if (state->directResumePending && !state->hostSession.running()) {
                const auto now = gint64(netgo::remote::monotonic_time_ms()*1000);
                const auto saved = state->directDevice->snapshot();
                if (now >= state->directResumeUntil || saved.value("resume", "").empty()) {
                    state->directResumePending = false; hostStatus("原 IP 或用户桌面未能在 60 秒内就绪，请手动开启共享");
                } else if (now >= state->nextShare && state->directDevice->desktopAvailable() &&
                           netgo::desktop_linux::DirectDevice::addressAvailable(saved.at("resume").get<std::string>())) {
                    state->nextShare = now + 10 * G_USEC_PER_SEC; shareDesktop(); state->directResumePending = false;
                }
            }
            return G_SOURCE_CONTINUE;
        }, nullptr);
        return;
    }
    state->timer = g_timeout_add(
        1000,
        [](void *) -> gboolean {
            if (!state->alive) {
                state->timer = 0;
                return G_SOURCE_REMOVE;
            }
            if (!state->jobs.idle() || state->cancelling)
                return G_SOURCE_CONTINUE;
            bool initial = !state->restoreChecked;
            bool resume = state->autoResume && !state->suspended;
            if (!initial && !resume && !state->viewing.active && !state->hostSession.running() &&
                !gtk_window_is_active(GTK_WINDOW(state->window))) {
                const auto now = g_get_monotonic_time();
                if (now < state->nextIdlePoll) return G_SOURCE_CONTINUE;
                state->nextIdlePoll = now + 5 * G_USEC_PER_SEC;
            } else state->nextIdlePoll = 0;
            bool retry = g_get_monotonic_time() >= state->nextRestore;
            if (retry)
                state->nextRestore = g_get_monotonic_time() + 30000000;
            auto version = state->epoch.current();
            auto knownProfiles = state->profilesRevision;
            auto expectedSite = state->site;
            state->jobs.poll(guarded([initial, resume, retry, version, knownProfiles, expectedSite] {
                if (!state->service.ensure(state->root, state->socket)) {
                    status("正在恢复连接服务…");
                    return;
                }
                auto snapshot = netgo::desktop_linux::readConnectionSnapshot(
                    [](const char *method, const char *path) { return call(method, path); },
                    initial, resume && retry, expectedSite, knownProfiles,
                    [version] { return state->epoch.matches(version); });
                mainThread([snapshot = std::move(snapshot), initial, version, expectedSite]() mutable {
                    if (!state->alive || !state->epoch.matches(version) || (!initial && state->site != expectedSite))
                        return;
                    const auto &value = snapshot.status;
                    if (snapshot.profiles) {
                        applyProfiles(std::move(*snapshot.profiles));
                        state->profilesRevision = snapshot.profilesRevision;
                    }
                    if (initial) {
                        state->restoreChecked = true;
                        auto saved = snapshot.settings.value("site", "");
                        if (!saved.empty()) {
                            state->site = saved;
                            state->loadingProfiles = true;
                            for (size_t i = 0; i < state->profileList.size(); ++i)
                                if (state->profileList[i].value("ID", "") == saved)
                                    gtk_drop_down_set_selected(GTK_DROP_DOWN(state->profiles), unsigned(i));
                            state->loadingProfiles = false;
                            state->autoResume = true;
                            gtk_check_button_set_active(GTK_CHECK_BUTTON(state->unattended), TRUE);
                        }
                    }
                    updateLabel(state->resources, snapshot.resources);
                    if (!state->viewing.active && !state->hostSession.running())
                        updateLabel(state->notice, value.value("state", "") + "  " + (snapshot.restoreError.empty() ? value.value("error", "") : snapshot.restoreError));
                    state->controlReady = value.value("remote_ready", false) && value.value("site_id", "") == state->site;
                    if (!value.value("remote_active", false) || value.value("site_id", "") != state->site) {
                        clearRemoteHosts();
                    } else if (state->controlReady && state->autoResume && !state->suspended && !state->hostSession.running() &&
                               g_get_monotonic_time() >= state->nextShare) {
                        state->nextShare = g_get_monotonic_time() + 30000000;
                        shareDesktop();
                    }
                });
            }));
            return G_SOURCE_CONTINUE;
        },
        nullptr);
    refresh();
}
} // namespace
int main(int argc, char **argv) {
    XInitThreads();
    if (argc == 2 && std::string(argv[1]) == "--version") {
        g_print("{\"version\":\"%s\",\"platform\":\"linux\",\"arch\":\"amd64\"}\n", NETGO_BUILD_VERSION);
        return 0;
    }
    State storage;
    state = &storage;
    auto config = g_get_user_config_dir();
    state->root = std::string(config) + "/NetGo";
    state->socket = state->root + "/client.sock";
    bool directMode = false;
#ifdef NETGO_REMOTE_ONLY
    directMode = true;
#endif
    for (int i = 1; i < argc; ++i) {
        if (std::string(argv[i]) == "--smoke")
            state->smoke = true;
        else if (std::string(argv[i]) == "--direct") {
            directMode = true;
        }
        else if (std::string(argv[i]) == "--resume-direct") { directMode = true; state->directResumePending = true; }
#ifndef NETGO_REMOTE_ONLY
        else if (std::string(argv[i]) == "--socket" && i + 1 < argc)
            state->socket = argv[++i];
#endif
        else
            return 2;
    }
    if (directMode) {
        try {
            state->root = std::string(config) + "/NetGoRemote";
            state->directDevice = std::make_unique<netgo::desktop_linux::DirectDevice>(state->root);
            state->direct = std::shared_ptr<const ng_direct_identity>(state->directDevice->key(), [](const auto *) {});
        } catch (const std::exception &e) { g_printerr("%s\n", e.what()); return 1; }
    }
    curl_global_init(CURL_GLOBAL_DEFAULT);
    auto app = gtk_application_new(state->direct ? "org.netgo.direct" : "org.netgo.desktop", G_APPLICATION_DEFAULT_FLAGS);
    g_signal_connect(app, "activate", callback(activate), nullptr);
    int result = g_application_run(G_APPLICATION(app), 1, argv);
    state->alive = false;
    stopRemote();
    state->hostSession.join();
    if (state->timer)
        g_source_remove(state->timer);
    state->jobs.stop();
    if (state->viewer.joinable())
        state->viewer.join();
    if (state->cancelJob.joinable())
        state->cancelJob.join();
    while (g_main_context_pending(nullptr))
        g_main_context_iteration(nullptr, FALSE);
    g_object_unref(app);
    curl_global_cleanup();
    return result;
}
