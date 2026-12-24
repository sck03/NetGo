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
    if (device && device->permits(request.user, request.caps)) {
        request.expires = device->trusted().at(request.user).expires;
        return true;
    }
    auto content = device ? L"请先核对控制端设备码：\n" + wide(request.user)
                          : L"站点账号：" + wide(request.user);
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
    TASKDIALOG_BUTTON durations[] = {{100, L"仅允许本次"}, {101, L"此设备免确认 1 天"},
        {107, L"此设备免确认 7 天"}, {130, L"此设备免确认 30 天"}};
    if (device) {
        dialog.cRadioButtons = 4;
        dialog.pRadioButtons = durations;
        dialog.nDefaultRadioButton = 100;
        dialog.pszFooter = L"15 秒未确认将拒绝。保存免确认权限会替换此设备的原授权，并关闭登录恢复。";
    }
    int button = IDNO, duration = 100;
    if (FAILED(TaskDialogIndirect(&dialog, &button, &duration, nullptr)) || button != IDYES ||
        !running() || request.expired || !desktopAvailable()) return false;
    if (device && duration > 100) {
        try {
            device->remember(request.user, request.caps, unsigned(duration - 100));
            request.expires = device->trusted().at(request.user).expires;
        } catch (const std::exception &e) {
            error = std::string("本次连接已拒绝，请检查授权保存状态：") + e.what();
            return false;
        }
    }
    return running() && !request.expired;
}
}
