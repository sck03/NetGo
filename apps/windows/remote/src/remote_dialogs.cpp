#include "remote_dialogs.hpp"
#include "netgo_remote.h"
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
GrantAction directGrantDialog(HWND owner, const std::string &peer, uint32_t caps,
                              const std::string &saved, const std::string &address) {
    const bool resume = !saved.empty();
    std::wstring text = L"免确认设备码：\n" + wide(peer) + L"\n\n";
    text += L"已授权：" + accessSummary(caps) + L"。\n\n";
    if (resume) text += L"登录后自动在 " + wide(saved) + L" 恢复共享。关闭窗口只结束本次共享。";
    else text += L"仅在手动共享时允许此设备免确认连接。";
    TASKDIALOG_BUTTON actions[] = {{101, L"撤销授权并立即停止共享"},
                                   {102, resume ? L"关闭登录恢复" : L"设置登录恢复…"}};
    TASKDIALOGCONFIG dialog{};
    dialog.cbSize = sizeof(dialog);
    dialog.hwndParent = owner;
    dialog.pszWindowTitle = L"管理独立直连";
    dialog.pszMainInstruction = L"本机授权";
    dialog.pszContent = text.c_str();
    dialog.dwCommonButtons = TDCBF_CANCEL_BUTTON;
    dialog.dwFlags = TDF_USE_COMMAND_LINKS | TDF_ALLOW_DIALOG_CANCELLATION;
    dialog.nDefaultButton = IDCANCEL;
    dialog.cButtons = resume || !address.empty() ? 2 : 1;
    dialog.pButtons = actions;
    int result{};
    if (FAILED(TaskDialogIndirect(&dialog, &result, nullptr, nullptr))) return GrantAction::cancel;
    if (result == 101) return GrantAction::revoke;
    if (result == 102) {
        if (!resume && MessageBoxW(owner, wide("以后每次登录 Windows 时打开直连窗口，在 " + address +
                " 共享当前桌面，并允许上述设备按已授权权限免确认连接？\n停止共享或撤销授权可取消登录恢复。").c_str(),
                L"确认登录恢复", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES) return GrantAction::cancel;
        return GrantAction::toggleResume;
    }
    return GrantAction::cancel;
}
} // namespace netgo::desktop
