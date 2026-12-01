#pragma once
#include <string>

namespace netgo::remote {
inline std::string input_feedback(const std::string& error) {
    if (error == "remote_input_unsupported")
        return "对方键盘布局不支持这次输入；可尝试发送剪贴板";
    return "输入已中断，可能已输入部分文字；请检查远端后再重试";
}
}
