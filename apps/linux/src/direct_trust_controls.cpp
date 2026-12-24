#include "direct_trust_controls.hpp"
#include "remote_workspace.hpp"
#include <vector>
namespace netgo::desktop_linux {
DirectTrustControls::DirectTrustControls(DirectDevice &device, GtkWindow *window, GtkWidget *box,
    std::function<std::pair<std::string, std::string>()> endpoint, std::function<void()> stop,
    std::function<void(bool)> saved, std::function<void(std::string)> status)
    : device_(device), window_(window), endpoint_(std::move(endpoint)), stop_(std::move(stop)),
      saved_(std::move(saved)), status_(std::move(status)) {
    auto *row=gtk_box_new(GTK_ORIENTATION_VERTICAL,8);gtk_box_append(GTK_BOX(box),row);
    peers_=gtk_drop_down_new(nullptr,nullptr);gtk_widget_set_hexpand(peers_,TRUE);gtk_box_append(GTK_BOX(row),peers_);
    g_signal_connect(peers_,"notify::selected",G_CALLBACK(+[](GObject *,GParamSpec *,void *p){static_cast<DirectTrustControls *>(p)->details();}),this);
    auto *copy=gtk_button_new_with_label("复制设备码");gtk_box_append(GTK_BOX(row),copy);
    g_signal_connect(copy,"clicked",G_CALLBACK(+[](GtkButton *,void *p){
        auto &self=*static_cast<DirectTrustControls *>(p);const auto peer=self.selected();
        if(!peer.empty()) gdk_clipboard_set_text(gtk_widget_get_clipboard(GTK_WIDGET(self.window_)),peer.c_str());
    }),this);
    auto *remove=gtk_button_new_with_label("撤销选中授权并停止共享");gtk_box_append(GTK_BOX(row),remove);
    g_signal_connect(remove,"clicked",G_CALLBACK(+[](GtkButton *,void *p){static_cast<DirectTrustControls *>(p)->revoke();}),this);
    details_=gtk_label_new("尚无已授权设备");gtk_label_set_wrap(GTK_LABEL(details_),TRUE);gtk_label_set_selectable(GTK_LABEL(details_),TRUE);
    gtk_box_append(GTK_BOX(box),details_);
    resume_=RemoteWorkspace::wrappedCheckButton("允许已授权设备在用户登录后恢复共享（原 IP；首次启用会重启共享以保存系统许可）");
    gtk_box_append(GTK_BOX(box),resume_);
    g_signal_connect(resume_,"toggled",G_CALLBACK(+[](GtkCheckButton *,void *p){static_cast<DirectTrustControls *>(p)->toggle();}),this);
    refresh();
}
std::string DirectTrustControls::selected() const {
    const auto index=gtk_drop_down_get_selected(GTK_DROP_DOWN(peers_));
    return index<entries_.size() ? entries_[index].at("id").get<std::string>() : std::string();
}
void DirectTrustControls::details() {
    const auto index=gtk_drop_down_get_selected(GTK_DROP_DOWN(peers_));
    const auto text=index<entries_.size() ? entries_[index].at("detail").get<std::string>() : "尚无已授权设备；确认连接时可选择免确认 1、7 或 30 天";
    if(text!=gtk_label_get_text(GTK_LABEL(details_))) gtk_label_set_text(GTK_LABEL(details_),text.c_str());
}
void DirectTrustControls::refresh() {
    const auto state=device_.snapshot();nlohmann::json entries=nlohmann::json::array();
    for(const auto &[code,grant]:state.at("devices").items()) {
        std::string permissions="观看";const auto caps=grant.at("caps").get<uint32_t>();
        for(const auto &[bit,name]:std::vector<std::pair<uint32_t,const char *>>{{2,"键鼠"},{4,"声音"},{8,"剪贴板"},{16,"上传"},{32,"下载"}})
            if(caps&bit) permissions+=std::string("、")+name;
        auto *date=g_date_time_new_from_unix_local(grant.at("expires").get<int64_t>());
        auto *formatted=date ? g_date_time_format(date,"%Y-%m-%d %H:%M") : nullptr;
        entries.push_back({{"id",code},{"detail","权限："+permissions+" · 到期 "+(formatted ? formatted:"未知")}});
        g_free(formatted);if(date) g_date_time_unref(date);
    }
    if(entries!=entries_) {
        const auto chosen=selected();entries_=std::move(entries);auto *model=gtk_string_list_new(nullptr);
        for(const auto &entry:entries_) gtk_string_list_append(model,entry.at("id").get<std::string>().c_str());
        gtk_drop_down_set_model(GTK_DROP_DOWN(peers_),G_LIST_MODEL(model));g_object_unref(model);
        if(!entries_.empty()) gtk_drop_down_set_selected(GTK_DROP_DOWN(peers_),0);
        for(size_t i=0;i<entries_.size();++i) if(entries_[i].at("id")==chosen) gtk_drop_down_set_selected(GTK_DROP_DOWN(peers_),unsigned(i));
    }
    details();updating_=true;gtk_check_button_set_active(GTK_CHECK_BUTTON(resume_),!state.value("resume","").empty());updating_=false;
}
void DirectTrustControls::revoke() {
    const auto peer=selected();if(peer.empty()){status_("请先选择已授权的控制端");return;}
    stop_();const auto result=ng_direct_device_revoke(device_.policy(),peer.c_str());refresh();
    status_(result ? "撤销保存或启动项清理失败，共享已停止；请检查存储后重试" : "已撤销所选设备，其他有效授权保留；登录恢复已关闭");
}
void DirectTrustControls::toggle() {
    if(updating_) return;
    const bool enabled=gtk_check_button_get_active(GTK_CHECK_BUTTON(resume_));
    const auto [address,mapping]=enabled ? endpoint_() : std::pair<std::string,std::string>{};
    const auto result=ng_direct_device_set_resume(device_.policy(),address.c_str(),mapping.c_str());refresh();
    saved_(result==0 && enabled);
    status_(result ? "登录恢复设置失败，请核对有效授权、本机 IP 和启动项权限" :
        enabled ? "登录恢复已保存；授权发生增删或替换后，需要重新勾选" : "登录恢复已关闭，设备授权保留");
}
}
