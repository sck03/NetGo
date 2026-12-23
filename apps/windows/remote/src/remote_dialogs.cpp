#include "remote_dialogs.hpp"
#include "netgo_remote.h"
#include <algorithm>
#include <commctrl.h>

namespace netgo::desktop {
std::wstring accessSummary(uint32_t caps) {
    std::wstring text = L"查看屏幕";
    if (caps & NG_REMOTE_INPUT) text += L"、操作键盘鼠标";
    if (caps & NG_REMOTE_AUDIO) text += L"、收听系统声音";
    if (caps & NG_REMOTE_CLIPBOARD) text += L"、读写文本剪贴板";
    if (caps & NG_REMOTE_UPLOAD) text += L"、上传至交换目录";
    if (caps & NG_REMOTE_DOWNLOAD) text += L"、从交换目录下载";
    return text;
}
uint32_t choosePermissions(HWND owner, HWND button, uint32_t selected, uint32_t available) {
    HMENU menu = CreatePopupMenu();
    if (!menu) return selected;
    AppendMenuW(menu, MF_STRING, NG_REMOTE_VIEW, L"恢复仅观看");
    AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
    const struct { uint32_t bit; const wchar_t *name; } choices[] = {
        {NG_REMOTE_INPUT, L"键鼠"}, {NG_REMOTE_AUDIO, L"收听电脑声音"}, {NG_REMOTE_CLIPBOARD, L"文本剪贴板"},
        {NG_REMOTE_UPLOAD, L"上传文件"}, {NG_REMOTE_DOWNLOAD, L"下载文件"}};
    for (auto [bit, name] : choices)
        AppendMenuW(menu, MF_STRING | (bit & selected ? MF_CHECKED : 0) | (bit & available ? 0 : MF_GRAYED), bit, name);
    RECT pos{};
    GetWindowRect(button, &pos);
    auto choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, pos.left, pos.bottom, 0, owner, nullptr);
    DestroyMenu(menu);
    return choice == NG_REMOTE_VIEW ? uint32_t(NG_REMOTE_VIEW) : selected ^ (uint32_t(choice) & available);
}
namespace {
constexpr int revoke = 101, toggle = 102, previous = 103, next = 104, firstDevice = 200;
constexpr size_t pageSize = 3;
HRESULT CALLBACK grantEvent(HWND dialog, UINT event, WPARAM, LPARAM, LONG_PTR) {
    if (event == TDN_CREATED || event == TDN_RADIO_BUTTON_CLICKED)
        SendMessageW(dialog, TDM_ENABLE_BUTTON, revoke, event == TDN_RADIO_BUTTON_CLICKED);
    return S_OK;
}
std::wstring grantLabel(const DirectGrants::value_type &entry) {
    const auto &[peer, grant] = entry;
    std::time_t expires = grant.expires;
    std::tm local{};
    wchar_t date[32]{};
    if (!localtime_s(&local, &expires)) std::wcsftime(date, 32, L"%Y-%m-%d %H:%M", &local);
    return wide(peer) + L"\n" + accessSummary(grant.caps) + L" · 至 " + date;
}
} // namespace
GrantChoice directGrantDialog(HWND owner, const DirectGrants &grants, const std::string &saved, const std::string &address) {
    if (grants.empty()) return {};
    const bool resume = !saved.empty();
    std::wstring text = resume ? L"登录后在 " + wide(saved) + L" 恢复共享。关闭窗口只结束本次共享。" : L"仅在手动共享时允许下列设备免确认连接。";
    text += L"\n登录恢复适用于全部有效设备。撤销任一设备会停止共享并关闭登录恢复。";
    TASKDIALOGCONFIG dialog{};
    dialog.cbSize = sizeof(dialog);
    dialog.hwndParent = owner;
    dialog.pszWindowTitle = L"管理独立直连";
    dialog.pszContent = text.c_str();
    dialog.dwCommonButtons = TDCBF_CANCEL_BUTTON;
    dialog.dwFlags = TDF_NO_DEFAULT_RADIO_BUTTON | TDF_ALLOW_DIALOG_CANCELLATION;
    dialog.nDefaultButton = IDCANCEL;
    dialog.pfCallback = grantEvent;
    for (size_t start = 0; start < grants.size();) {
        const size_t end = std::min(start + pageSize, grants.size());
        const auto title = L"本机授权 · " + std::to_wstring(start + 1) + L"–" + std::to_wstring(end) + L" / " + std::to_wstring(grants.size());
        dialog.pszMainInstruction = title.c_str();
        std::wstring labels[pageSize];
        TASKDIALOG_BUTTON radios[pageSize];
        auto it = std::next(grants.begin(), start);
        for (size_t i = start; i < end; ++i, ++it) {
            labels[i - start] = grantLabel(*it);
            radios[i - start] = {firstDevice + int(i), labels[i - start].c_str()};
        }
        TASKDIALOG_BUTTON actions[4]{{revoke, L"撤销并停止共享"}};
        dialog.cButtons = 1;
        if (resume || !address.empty()) actions[dialog.cButtons++] = {toggle, resume ? L"关闭登录恢复" : L"设置登录恢复…"};
        if (start) actions[dialog.cButtons++] = {previous, L"上一页"};
        if (end < grants.size()) actions[dialog.cButtons++] = {next, L"下一页"};
        dialog.pButtons = actions;
        dialog.cRadioButtons = UINT(end - start);
        dialog.pRadioButtons = radios;
        int result{}, selected{};
        if (FAILED(TaskDialogIndirect(&dialog, &result, &selected, nullptr))) return {};
        if (result == previous && start) { start -= pageSize; continue; }
        if (result == next) { start = end; continue; }
        const int index = selected - firstDevice;
        if (result == revoke && index >= int(start) && index < int(end))
            return {GrantAction::revoke, std::next(grants.begin(), index)->first};
        if (result != toggle) return {};
        if (!resume && MessageBoxW(owner, wide("以后每次登录 Windows 时打开直连窗口，在 " + address +
                " 共享当前桌面，并允许全部 " + std::to_string(grants.size()) + " 台设备按已授权权限免确认连接？\n停止共享或撤销授权可取消登录恢复。").c_str(),
                L"确认登录恢复", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES) return {};
        return {GrantAction::toggleResume, {}};
    }
    return {};
}
} // namespace netgo::desktop
