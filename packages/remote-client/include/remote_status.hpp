#pragma once
#include <string>
#include <string_view>

namespace netgo::remote {
// Shared desktop presentation of domain errors; policy remains server-owned.
inline std::string accessMessage(std::string_view code) {
    if (code == "remote_connected") return "远程桌面已连接";
    if (code == "remote_waiting_consent") return "等待主机确认…";
    if (code == "remote_disconnected") return "远程桌面已结束";
    if (code == "remote_host_busy") return "对方正在使用远程桌面，请稍后刷新";
    if (code == "remote_host_unavailable") return "对方暂不可连接，请检查 VPN 和桌面共享";
    if (code == "remote_view_forbidden") return "当前账号没有观看权限";
    if (code == "remote_invalid_page") return "主机列表响应无效，请刷新后重试";
    if (code == "remote_clock_invalid" || code == "remote_generation_invalid") return "服务端远控信息不完整，请同步更新服务端与客户端";
    if (code == "remote_failed") return "远程桌面连接失败，请重试";
    if (code == "remote_audio_unavailable") return "远程音频不可用";
    if (code == "remote_decoder_stalled" || code == "remote_decoder_backpressure") return "画面处理持续繁忙，连接已结束，请重试";
    if (code == "remote_decoder_failed") return "无法解码远程画面，连接已结束";
    if (code == "remote_decoder_unavailable") return "当前系统无法解码此远程画面";
    if (code == "remote_input_result_timeout") return "对方未返回输入结果，连接已结束。请检查远端后再重试";
    if (code == "remote_access_disabled") return "此账号未启用远程桌面，请联系管理员调整远控限额";
    if (code == "remote_session_limit") return "远控连接数已达上限，请先结束已有连接";
    if (code == "remote_capacity_exceeded") return "远控服务暂时繁忙，请稍后重试";
    return std::string(code);
}
inline std::string desktopScope(std::string_view scope) {
    return scope == "user_session" ? "已登录用户桌面" : "桌面范围未知";
}
}
