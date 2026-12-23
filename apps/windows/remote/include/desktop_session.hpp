#pragma once
#include "common.hpp"
#include <wtsapi32.h>

namespace netgo::desktop {
// Capture belongs to the original interactive logon, never a service desktop.
inline bool desktopAvailable() noexcept {
    DWORD session{}, bytes{};
    LPWSTR buffer{};
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &session) || !session ||
        !WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, session, WTSSessionInfoEx, &buffer, &bytes))
        return false;
    auto *info = reinterpret_cast<const WTSINFOEXW *>(buffer);
    bool allowed = false;
    if (info && bytes >= sizeof(*info) && info->Level == 1) {
        const auto &state = info->Data.WTSInfoExLevel1;
        allowed = state.SessionId == session && state.SessionState == WTSActive && state.SessionFlags == WTS_SESSIONSTATE_UNLOCK;
    }
    WTSFreeMemory(buffer);
    return allowed;
}
}
