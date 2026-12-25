#include "remote_consent.hpp"
#include "remote_dialogs.hpp"
#include "desktop_session.hpp"
#include <commctrl.h>

namespace netgo::desktop {
namespace {
struct DialogLifetime {
    ConsentRequest &request;
    const std::function<bool()> &running;
};
HRESULT CALLBACK consentTimer(HWND dialog, UINT event, WPARAM elapsed, LPARAM, LONG_PTR data) {
    auto &lifetime = *reinterpret_cast<DialogLifetime *>(data);
    if (event == TDN_TIMER && (!lifetime.running() || lifetime.request.expired || elapsed >= 15000))
        SendMessageW(dialog, TDM_CLICK_BUTTON, IDNO, 0);
    return S_OK;
}
}
bool confirmConsent(HWND owner, DirectDevice *device, ConsentRequest &request,
                    const std::function<bool()> &running, std::string &error) {
    if (!running() || request.expired || !desktopAvailable()) return false;
    if (device) {
        if (const auto saved = device->savedAccess(request.user, request.caps)) {
            request.caps = saved->caps;
            request.expires = saved->expires;
            return true;
        }
        const auto selection = chooseIncoming(owner, request.user, request.caps, [&] {
            return running() && !request.expired;
        });
        if (!selection || !running() || request.expired || !desktopAvailable()) return false;
        request.caps = selection->caps;
        if (selection->days) {
            try {
                device->remember(request.user, request.caps, selection->days);
                request.expires = device->trusted().at(request.user).expires;
            } catch (const std::exception &e) {
                error = std::string("本次连接已拒绝，请检查授权保存状态：") + e.what();
                return false;
            }
        }
        return running() && !request.expired;
    }
    auto content = L"站点账号：" + wide(request.user);
    content += L"\n请求权限：" + accessSummary(request.caps) + L"。";
    DialogLifetime lifetime{request, running};
    TASKDIALOGCONFIG dialog{};
    dialog.cbSize = sizeof(dialog);
    dialog.hwndParent = owner;
    dialog.dwFlags = TDF_CALLBACK_TIMER | TDF_ALLOW_DIALOG_CANCELLATION;
    dialog.pszWindowTitle = L"NetGo 远程协助";
    dialog.pszMainInstruction = L"是否允许本次连接？";
    dialog.pszContent = content.c_str();
    dialog.pszFooter = L"15 秒内未确认将自动拒绝。";
    dialog.dwCommonButtons = TDCBF_YES_BUTTON | TDCBF_NO_BUTTON;
    dialog.nDefaultButton = IDNO;
    dialog.pfCallback = consentTimer;
    dialog.lpCallbackData = reinterpret_cast<LONG_PTR>(&lifetime);
    int button = IDNO;
    return SUCCEEDED(TaskDialogIndirect(&dialog, &button, nullptr, nullptr)) && button == IDYES &&
        running() && !request.expired && desktopAvailable();
}
}
