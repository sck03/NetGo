#pragma once
#include "direct_device.hpp"
#include <gtk/gtk.h>
#include <functional>
namespace netgo::desktop_linux {
class DirectTrustControls {
    DirectDevice &device_;
    GtkWindow *window_;
    GtkWidget *peers_, *details_, *resume_;
    nlohmann::json entries_ = nlohmann::json::array();
    bool updating_ = false;
    std::function<std::pair<std::string, std::string>()> endpoint_;
    std::function<void()> stop_;
    std::function<void(bool)> saved_;
    std::function<void(std::string)> status_;
    std::string selected() const;
    void details();
    void revoke();
    void toggle();
public:
    DirectTrustControls(DirectDevice &, GtkWindow *, GtkWidget *box,
        std::function<std::pair<std::string, std::string>()> endpoint,
        std::function<void()> stop, std::function<void(bool)> saved,
        std::function<void(std::string)> status);
    void refresh();
};
}
