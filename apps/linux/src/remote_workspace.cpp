#include "remote_workspace.hpp"

namespace netgo::desktop_linux {
namespace {
GtkWidget *column(int spacing) { return gtk_box_new(GTK_ORIENTATION_VERTICAL, spacing); }
GtkWidget *label(const char *text, const char *style) {
    auto value = gtk_label_new(text);
    gtk_label_set_xalign(GTK_LABEL(value), 0);
    gtk_label_set_wrap(GTK_LABEL(value), TRUE);
    gtk_widget_add_css_class(value, style);
    return value;
}
void margin(GtkWidget *widget, int value) {
    gtk_widget_set_margin_start(widget, value); gtk_widget_set_margin_end(widget, value);
    gtk_widget_set_margin_top(widget, value); gtk_widget_set_margin_bottom(widget, value);
}
} // namespace
RemoteWorkspace::RemoteWorkspace(GtkWindow *window, bool direct) {
    auto css = gtk_css_provider_new();
    gtk_css_provider_load_from_string(css, R"CSS(
        .netgo-workspace { background: @theme_bg_color; }
        .netgo-card { background: @theme_base_color; border: 1px solid alpha(@theme_fg_color, .14); border-radius: 16px; padding: 16px; }
        .netgo-title { font-size: 22px; font-weight: 700; }
        .netgo-heading { font-size: 16px; font-weight: 600; }
        .netgo-muted { color: alpha(@theme_fg_color, .65); }
        .netgo-stage { background: #111827; border-radius: 12px; min-height: 240px; }
        .netgo-empty { color: #cbd5e1; }
        .netgo-workspace button { border-radius: 8px; min-height: 34px; }
        .netgo-workspace button.suggested-action { background: #2563eb; color: white; }
    )CSS");
    gtk_style_context_add_provider_for_display(gtk_widget_get_display(GTK_WIDGET(window)), GTK_STYLE_PROVIDER(css), GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    g_object_unref(css);
    auto root = column(16); margin(root, 16);
    gtk_widget_add_css_class(root, "netgo-workspace");
    gtk_window_set_child(window, root);
    auto header = column(4);
    gtk_box_append(GTK_BOX(header), label("NetGo 远程桌面", "netgo-title"));
    gtk_box_append(GTK_BOX(header), label(direct ? "独立直连 · 无需站点账号" : "站点连接 · 已授权设备", "netgo-muted"));
    gtk_box_append(GTK_BOX(root), header);
    auto split = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_widget_set_vexpand(split, TRUE); gtk_box_append(GTK_BOX(root), split);
    sidebar = column(12); gtk_widget_add_css_class(sidebar, "netgo-card");
    auto scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_min_content_width(GTK_SCROLLED_WINDOW(scroll), 320);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), sidebar);
    gtk_paned_set_start_child(GTK_PANED(split), scroll);
    gtk_paned_set_resize_start_child(GTK_PANED(split), FALSE);
    gtk_paned_set_shrink_start_child(GTK_PANED(split), FALSE);
    gtk_paned_set_position(GTK_PANED(split), 336);
    session = column(12); gtk_widget_add_css_class(session, "netgo-card");
    gtk_widget_set_margin_start(session, 16);
    gtk_widget_set_hexpand(session, TRUE);
    gtk_paned_set_end_child(GTK_PANED(split), session);
    toolbar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    auto title = label("远程会话", "netgo-heading"); gtk_widget_set_hexpand(title, TRUE);
    gtk_box_append(GTK_BOX(toolbar), title); gtk_box_append(GTK_BOX(session), toolbar);
    tools = column(8);
    auto expander = gtk_expander_new("剪贴板与文件");
    auto toolsScroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(toolsScroll), GTK_POLICY_AUTOMATIC, GTK_POLICY_NEVER);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(toolsScroll), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(toolsScroll), tools);
    gtk_expander_set_child(GTK_EXPANDER(expander), toolsScroll);
    gtk_box_append(GTK_BOX(session), expander);
}
void RemoteWorkspace::section(GtkWidget *box, const char *title) {
    gtk_box_append(GTK_BOX(box), label(title, "netgo-heading"));
}
GtkWidget *RemoteWorkspace::wrappedCheckButton(const char *text) {
    auto button = gtk_check_button_new();
    auto caption = gtk_label_new(text);
    gtk_label_set_wrap(GTK_LABEL(caption), TRUE);
    gtk_label_set_xalign(GTK_LABEL(caption), 0);
    gtk_check_button_set_child(GTK_CHECK_BUTTON(button), caption);
    return button;
}
void RemoteWorkspace::status(GtkWidget *value) const {
    g_object_ref(value);
    gtk_box_remove(GTK_BOX(gtk_widget_get_parent(value)), value);
    gtk_label_set_wrap(GTK_LABEL(value), TRUE); gtk_label_set_xalign(GTK_LABEL(value), 0);
    gtk_widget_add_css_class(value, "netgo-muted");
    gtk_box_append(GTK_BOX(session), value);
    g_object_unref(value);
}
void RemoteWorkspace::picture(GtkWidget *value) const {
    auto overlay = gtk_overlay_new();
    gtk_widget_add_css_class(overlay, "netgo-stage"); gtk_widget_set_vexpand(overlay, TRUE);
    gtk_overlay_set_child(GTK_OVERLAY(overlay), value);
    auto empty = gtk_label_new("尚未连接远程桌面\n从左侧连接设备，或开启本机共享");
    gtk_label_set_justify(GTK_LABEL(empty), GTK_JUSTIFY_CENTER);
    gtk_widget_add_css_class(empty, "netgo-empty"); gtk_widget_set_can_target(empty, FALSE);
    gtk_overlay_add_overlay(GTK_OVERLAY(overlay), empty);
    g_signal_connect(value, "notify::paintable", G_CALLBACK(+[](GObject *picture, GParamSpec *, gpointer hint) {
        gtk_widget_set_visible(GTK_WIDGET(hint), gtk_picture_get_paintable(GTK_PICTURE(picture)) == nullptr);
    }), empty);
    gtk_box_append(GTK_BOX(session), overlay);
}
} // namespace netgo::desktop_linux
