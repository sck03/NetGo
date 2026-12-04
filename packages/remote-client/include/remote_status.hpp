#pragma once
#include <string>
#include <string_view>

namespace netgo::remote {
// Shared desktop presentation of domain errors; policy remains server-owned.
inline std::string accessMessage(std::string_view code) {
    if (code == "remote_access_disabled") return "此账号未启用远程桌面，请联系管理员调整远控限额";
    if (code == "remote_session_limit") return "远控连接数已达上限，请先结束已有连接";
    if (code == "remote_capacity_exceeded") return "远控服务暂时繁忙，请稍后重试";
    return std::string(code);
}
inline std::string desktopScope(std::string_view scope) {
    return scope == "user_session" ? "已登录用户桌面" : "桌面范围未知";
}
}
