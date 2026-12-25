#include "remote_session_menu.hpp"
#include "netgo_remote.h"
#include <commdlg.h>
#include <algorithm>
#include <memory>

namespace netgo::desktop {
std::string chooseFile(HWND owner, bool save, const std::string &name) {
    wchar_t path[32768]{};
    auto initial = wide(name);
    if (initial.size() < 32768)
        std::copy(initial.begin(), initial.end(), path);
    OPENFILENAMEW o{};
    o.lStructSize = sizeof(o);
    o.hwndOwner = owner;
    o.lpstrFile = path;
    o.nMaxFile = 32768;
    o.lpstrFilter = L"所有文件\0*.*\0\0";
    o.lpstrTitle = save ? L"保存下载（请使用新的文件名）" : L"上传文件";
    o.Flags = OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | (save ? 0 : OFN_FILEMUSTEXIST);
    if (!(save ? GetSaveFileNameW(&o) : GetOpenFileNameW(&o)))
        return {};
    if (save && std::filesystem::exists(path)) {
        throw Error("目标文件已存在，请选择其他文件名；下载不会覆盖原文件");
    }
    return utf8(path);
}

SessionChoice sessionMenu(HWND owner, HWND anchor, bool options, bool direct, uint32_t caps,
                          bool inputPaused, bool audioMuted, const std::vector<std::string> &files) {
    // The popup runs a nested message loop. Keep the names associated with the displayed items.
    const std::unique_ptr<std::remove_pointer_t<HMENU>, decltype(&DestroyMenu)> popup(CreatePopupMenu(), DestroyMenu);
    const auto menu = popup.get();
    if (!menu) return {};
    const auto names = !options && (caps & NG_REMOTE_DOWNLOAD) ? files : std::vector<std::string>{};
    auto item = [&](uint32_t bit, SessionAction id, const wchar_t *title, bool checked = false) {
        AppendMenuW(menu, MF_STRING | ((caps & bit) ? MF_ENABLED : MF_GRAYED) | (checked ? MF_CHECKED : 0),
                    UINT(id), title);
    };
    if (options) {
        item(NG_REMOTE_INPUT, SessionAction::toggleInput, L"操作键盘和鼠标", (caps & NG_REMOTE_INPUT) && !inputPaused);
        item(NG_REMOTE_AUDIO, SessionAction::toggleSound, L"播放对方声音", (caps & NG_REMOTE_AUDIO) && !audioMuted);
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
    }
    if (options || !direct) {
        item(NG_REMOTE_CLIPBOARD, SessionAction::sendText, L"发送本机剪贴板");
        item(NG_REMOTE_CLIPBOARD, SessionAction::receiveText, L"获取远端剪贴板");
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
    }
    if (options) {
        item(NG_REMOTE_VIEW, SessionAction::showAccess, L"查看本次授权…");
    } else {
        item(NG_REMOTE_UPLOAD, SessionAction::upload, L"上传文件…");
        item(NG_REMOTE_DOWNLOAD, SessionAction::refreshFiles, L"刷新远端文件列表");
        item(NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD, SessionAction::cancelTransfer, L"取消文件传输");
        if (direct && (~caps & (NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD))) {
            AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
            item(NG_REMOTE_VIEW, SessionAction::showAccess, L"查看本次授权…");
        }
    }
    for (size_t i = 0; i < names.size(); ++i) {
        auto label = L"下载：" + wide(names[i]);
        // Escape menu accelerators in filenames.
        for (size_t pos = 0; (pos = label.find(L'&', pos)) != std::wstring::npos; pos += 2)
            label.insert(pos, 1, L'&');
        AppendMenuW(menu, MF_STRING, UINT(SessionAction::download) + i, label.c_str());
    }
    RECT bounds{};
    GetWindowRect(anchor, &bounds);
    const UINT selected = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                                         bounds.left, bounds.bottom, 0, owner, nullptr);
    if (selected < UINT(SessionAction::download)) return {SessionAction(selected), {}};
    const auto index = selected - UINT(SessionAction::download);
    if (index >= names.size()) return {};
    return {SessionAction::download, names[index]};
}
} // namespace netgo::desktop
