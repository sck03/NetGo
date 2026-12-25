#include "remote_dialogs.hpp"
#include "remote_access_ids.h"
#include "remote_files.hpp"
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
std::wstring deviceNumber(const std::string &code) {
    // Display only. Short numbers are never used for lookup, pinning or consent.
    const auto value = std::stoull(sha256(code).substr(0, 16), nullptr, 16) % 1000000000000ULL;
    auto digits = std::to_wstring(value + 1000000000000ULL).substr(1);
    return digits.substr(0, 4) + L" " + digits.substr(4, 4) + L" " + digits.substr(8);
}
bool validControllerCode(const std::string &code, const std::string &local) {
    if (code.size() != 43 || code == local) return false;
    try {
        auto key = remote::decode64(code, 32);
        return key.size() == 32 && remote::encode64(key.data(), key.size()) == code;
    } catch (const std::exception &) { return false; }
}
namespace {
constexpr struct { int id; uint32_t bit; } options[] = {
    {IDC_REMOTE_VIEW, NG_REMOTE_VIEW}, {IDC_REMOTE_INPUT, NG_REMOTE_INPUT},
    {IDC_REMOTE_AUDIO, NG_REMOTE_AUDIO}, {IDC_REMOTE_CLIPBOARD, NG_REMOTE_CLIPBOARD},
    {IDC_REMOTE_UPLOAD, NG_REMOTE_UPLOAD}, {IDC_REMOTE_DOWNLOAD, NG_REMOTE_DOWNLOAD}};
constexpr unsigned durations[] = {0, 1, 7, 30};
struct AccessDialog {
    GrantRequest choice;
    uint32_t available;
    std::string local{};
    const DirectGrants *grants = nullptr;
    const std::function<bool()> *running = nullptr;
    ULONGLONG deadline = 0;
};
void select(HWND dialog, uint32_t mask) {
    for (const auto &[id, bit] : options)
        CheckDlgButton(dialog, id, mask & bit ? BST_CHECKED : BST_UNCHECKED);
}
void checkPeer(HWND dialog, AccessDialog &state) {
    wchar_t buffer[128]{};
    GetDlgItemTextW(dialog, IDC_REMOTE_PEER, buffer, int(std::size(buffer)));
    auto &peer = state.choice.peer;
    peer = utf8(buffer);
    const bool valid = validControllerCode(peer, state.local);
    EnableWindow(GetDlgItem(dialog, IDOK), valid);
    std::wstring hint = peer.empty() ? L"请通过可信渠道获取完整设备码，短号不能授权。" :
        peer == state.local ? L"这是本机的设备码，请粘贴控制端的设备码。" : L"请输入控制端的 43 位完整设备码。";
    if (valid) hint = L"设备短号  " + deviceNumber(peer) +
        (state.grants->contains(peer) ? L"  ·  将替换该设备原有授权" : L"  ·  请核对完整设备码");
    SetDlgItemTextW(dialog, IDC_REMOTE_HINT, hint.c_str());
}
INT_PTR CALLBACK accessEvent(HWND dialog, UINT message, WPARAM w, LPARAM l) try {
    auto *state = reinterpret_cast<AccessDialog *>(GetWindowLongPtrW(dialog, DWLP_USER));
    if (message == WM_INITDIALOG) {
        state = reinterpret_cast<AccessDialog *>(l);
        SetWindowLongPtrW(dialog, DWLP_USER, l);
        for (const auto &[id, bit] : options)
            EnableWindow(GetDlgItem(dialog, id), bit != NG_REMOTE_VIEW && (state->available & bit));
        select(dialog, state->choice.caps & state->available);
        if (!state->running && !state->grants) return TRUE;
        if (state->running) {
            SetWindowTextW(dialog, L"NetGo · 允许本次远程协助？");
            SetDlgItemTextW(dialog, IDC_REMOTE_TITLE, L"请核对控制端身份，只勾选允许对方使用的功能。");
            SetDlgItemTextW(dialog, IDC_REMOTE_PEER_LABEL, L"控制端完整设备码");
            SendDlgItemMessageW(dialog, IDC_REMOTE_PEER, EM_SETREADONLY, TRUE, 0);
            SetDlgItemTextW(dialog, IDC_REMOTE_PEER, wide(state->choice.peer).c_str());
            SetDlgItemTextW(dialog, IDC_REMOTE_HINT, (L"设备短号  " + deviceNumber(state->choice.peer)).c_str());
            SetDlgItemTextW(dialog, IDC_REMOTE_NOTE, L"15 秒未确认将拒绝。保存免确认授权会关闭登录恢复。");
            SetDlgItemTextW(dialog, IDOK, L"允许连接");
            SetDlgItemTextW(dialog, IDCANCEL, L"拒绝");
            state->deadline = GetTickCount64() + 15000;
            if (!SetTimer(dialog, 1, 200, nullptr)) { EndDialog(dialog, IDCANCEL); return TRUE; }
        } else {
            SendDlgItemMessageW(dialog, IDC_REMOTE_PEER, EM_SETLIMITTEXT, 127, 0);
            checkPeer(dialog, *state);
        }
        for (auto days : durations) {
            if (!days && !state->running) continue;
            const auto label = days ? std::to_wstring(days) + L" 天免确认" : L"仅允许本次";
            SendDlgItemMessageW(dialog, IDC_REMOTE_DAYS, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(label.c_str()));
        }
        SendDlgItemMessageW(dialog, IDC_REMOTE_DAYS, CB_SETCURSEL, 0, 0);
        SetFocus(GetDlgItem(dialog, state->running ? IDCANCEL : IDC_REMOTE_PEER));
        return FALSE;
    }
    if (!state) return FALSE;
    if (message == WM_TIMER && state->running) {
        if (!(*state->running)() || GetTickCount64() >= state->deadline) EndDialog(dialog, IDCANCEL);
        return TRUE;
    }
    if (message != WM_COMMAND) return FALSE;
    switch (LOWORD(w)) {
    case IDC_REMOTE_PEER:
        if (state->grants && HIWORD(w) == EN_CHANGE) checkPeer(dialog, *state);
        return TRUE;
    case IDC_REMOTE_RESET: select(dialog, NG_REMOTE_VIEW); return TRUE;
    case IDC_REMOTE_ALL: select(dialog, state->available); return TRUE;
    case IDCANCEL: EndDialog(dialog, IDCANCEL); return TRUE;
    case IDOK: {
        auto &choice = state->choice;
        if (state->running && (!(*state->running)() || GetTickCount64() >= state->deadline)) {
            EndDialog(dialog, IDCANCEL);
            return TRUE;
        }
        if (state->grants && !validControllerCode(choice.peer, state->local)) return TRUE;
        choice.caps = NG_REMOTE_VIEW;
        for (const auto &[id, bit] : options)
            if (IsDlgButtonChecked(dialog, id) == BST_CHECKED) choice.caps |= bit & state->available;
        if (state->grants || state->running) {
            auto index = SendDlgItemMessageW(dialog, IDC_REMOTE_DAYS, CB_GETCURSEL, 0, 0);
            if (index < 0) return TRUE;
            if (state->grants) ++index;
            if (size_t(index) >= std::size(durations)) return TRUE;
            choice.days = durations[index];
        }
        EndDialog(dialog, IDOK);
        return TRUE;
    }
    }
    return FALSE;
} catch (...) {
    EndDialog(dialog, IDCANCEL);
    return TRUE;
}
bool showAccess(HWND owner, AccessDialog &state) {
    const int id = state.grants || state.running ? IDD_DIRECT_GRANT : IDD_REMOTE_ACCESS;
    return DialogBoxParamW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(id), owner, accessEvent,
                           reinterpret_cast<LPARAM>(&state)) == IDOK;
}
constexpr int revoke = 101, toggle = 102, previous = 103, next = 104, add = 105, firstDevice = 200;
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
    return deviceNumber(peer) + L"  ·  至 " + date + L"\n" + wide(peer) + L"\n" + accessSummary(grant.caps);
}
} // namespace
uint32_t choosePermissions(HWND owner, uint32_t selected, uint32_t available) {
    AccessDialog state{{{}, selected, 0}, available};
    return showAccess(owner, state) ? state.choice.caps : selected;
}
std::optional<GrantRequest> chooseIncoming(HWND owner, const std::string &peer, uint32_t offered,
                                           const std::function<bool()> &running) {
    AccessDialog state{{peer, offered & (NG_REMOTE_VIEW | NG_REMOTE_INPUT), 0}, offered};
    state.running = &running;
    if (!showAccess(owner, state)) return std::nullopt;
    return state.choice;
}
std::optional<GrantRequest> chooseGrant(HWND owner, const std::string &local, const DirectGrants &grants) {
    AccessDialog state{{{}, NG_REMOTE_VIEW, 1}, NG_REMOTE_ALL_CAPABILITIES, local, &grants};
    if (!showAccess(owner, state)) return std::nullopt;
    const auto &choice = state.choice;
    const auto text = L"允许设备 " + deviceNumber(choice.peer) + L" 在 " + std::to_wstring(choice.days) +
        L" 天内免确认连接？\n\n完整设备码：" + wide(choice.peer) + L"\n权限：" + accessSummary(choice.caps) +
        L"\n\n请核对完整设备码。保存将替换该设备的原授权并关闭登录恢复。";
    if (MessageBoxW(owner, text.c_str(), L"确认无人值守授权", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES)
        return std::nullopt;
    return choice;
}
GrantChoice directGrantDialog(HWND owner, const DirectGrants &grants, const std::string &saved,
                              const std::string &address, bool sharing) {
    if (grants.empty()) {
        if (!sharing) return {GrantAction::add, {}};
        MessageBoxW(owner, L"暂无授权设备。请先停止本机共享再添加，或在对方连接时选择免确认期限。",
                    L"无人值守授权", MB_OK | MB_ICONINFORMATION);
        return {};
    }
    const bool resume = !saved.empty();
    std::wstring text = resume ? L"登录后在 " + wide(saved) + L" 恢复共享。关闭窗口只结束本次共享。" : L"仅在手动共享时允许下列设备免确认连接。";
    text += L"\n登录恢复适用于全部有效设备。撤销任一设备会停止共享并关闭登录恢复。";
    if (sharing) text += L"\n请先停止共享再添加或更新设备。";
    TASKDIALOGCONFIG dialog{};
    dialog.cbSize = sizeof(dialog);
    dialog.hwndParent = owner;
    dialog.pszWindowTitle = L"无人值守授权";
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
        TASKDIALOG_BUTTON actions[5]{{revoke, L"撤销并停止共享"}};
        dialog.cButtons = 1;
        if (!sharing) actions[dialog.cButtons++] = {add, L"添加或更新设备…"};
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
        if (result == add && !sharing) return {GrantAction::add, {}};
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
