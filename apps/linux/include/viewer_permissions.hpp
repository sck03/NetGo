#pragma once
#include "netgo_remote.h"
#include <gtk/gtk.h>
#include <cstdint>

namespace netgo::desktop_linux {
// Owned by the GTK thread. Only an immutable mask crosses into the viewer.
class ViewerPermissions {
    struct Option { uint32_t bit; const char *label; GtkWidget *widget{}; };
    Option options[5]{{NG_REMOTE_INPUT, "键鼠"}, {NG_REMOTE_AUDIO, "播放对方声音"},
        {NG_REMOTE_CLIPBOARD, "文本剪贴板"}, {NG_REMOTE_UPLOAD, "上传文件"}, {NG_REMOTE_DOWNLOAD, "下载文件"}};
    GtkWidget *button{};
    void update() const {
        int count = 0;
        for (auto &item : options) count += gtk_check_button_get_active(GTK_CHECK_BUTTON(item.widget));
        auto label = count ? g_strdup_printf("本次权限 · 观看及 %d 项", count) : g_strdup("本次权限 · 仅观看");
        gtk_menu_button_set_label(GTK_MENU_BUTTON(button), label);
        g_free(label);
    }
public:
    void append(GtkWidget *row) {
        button = gtk_menu_button_new();
        auto popup = gtk_popover_new();
        auto box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
        for (auto &item : options) {
            item.widget = gtk_check_button_new_with_label(item.label);
            gtk_box_append(GTK_BOX(box), item.widget);
            g_signal_connect(item.widget, "toggled", G_CALLBACK(+[](GtkCheckButton *, gpointer data) {
                static_cast<ViewerPermissions *>(data)->update();
            }), this);
        }
        update();
        gtk_popover_set_child(GTK_POPOVER(popup), box);
        gtk_menu_button_set_popover(GTK_MENU_BUTTON(button), popup);
        gtk_box_append(GTK_BOX(row), button);
    }
    void setEnabled(bool enabled) const { gtk_widget_set_sensitive(button, enabled); }
    uint32_t begin() const {
        uint32_t caps = NG_REMOTE_VIEW;
        for (auto &item : options)
            if (gtk_check_button_get_active(GTK_CHECK_BUTTON(item.widget))) caps |= item.bit;
        setEnabled(false);
        return caps;
    }
    void reset() const {
        for (auto &item : options) gtk_check_button_set_active(GTK_CHECK_BUTTON(item.widget), FALSE);
    }
    void finish() const {
        reset();
        setEnabled(true);
    }
};
}
