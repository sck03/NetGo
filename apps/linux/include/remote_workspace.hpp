#pragma once
#include <gtk/gtk.h>

namespace netgo::desktop_linux {
// GTK owns the widgets; this module contains no session or permission state.
struct RemoteWorkspace {
    GtkWidget *sidebar{}, *session{}, *toolbar{}, *tools{};
    explicit RemoteWorkspace(GtkWindow *window, bool direct);
    static void section(GtkWidget *box, const char *title);
    static GtkWidget *wrappedCheckButton(const char *text);
    void status(GtkWidget *label) const;
    void picture(GtkWidget *picture) const;
};
} // namespace netgo::desktop_linux
