#include "common.hpp"
#include "startup.hpp"
namespace netgo {
static void loginItem(const wchar_t *name, const std::wstring &value) {
    HKEY key = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Run", 0, nullptr,
                        0, KEY_SET_VALUE, nullptr, &key, nullptr) != ERROR_SUCCESS)
        throw Error("startup_setting_failed");
    if (!value.empty()) {
        auto e = RegSetValueExW(key, name, 0, REG_SZ, reinterpret_cast<const BYTE *>(value.c_str()),
                                DWORD((value.size() + 1) * sizeof(wchar_t)));
        RegCloseKey(key);
        if (e != ERROR_SUCCESS)
            throw Error("startup_setting_failed");
    } else {
        const auto e = RegDeleteValueW(key, name);
        RegCloseKey(key);
        if (e != ERROR_SUCCESS && e != ERROR_FILE_NOT_FOUND)
            throw Error("startup_setting_failed");
    }
}
void startup(bool enabled) {
    std::wstring command;
    if (enabled) command = L"\"" + (executableDir() / L"NetGo.exe").wstring() + L"\" --tray";
    loginItem(L"NetGoNative", command);
}
void directStartup(bool enabled) {
    std::wstring command;
    if (enabled) {
        wchar_t exe[MAX_PATH]{};
        const auto n = GetModuleFileNameW(nullptr, exe, MAX_PATH);
        if (!n || n >= MAX_PATH) throw Error("无法获取程序路径");
        command = L"\"" + std::wstring(exe, n) + L"\" --direct-resume";
        if (command.size() >= MAX_PATH) throw Error("程序路径过长，无法配置登录恢复");
    }
    loginItem(L"NetGoRemote", command);
}
}
