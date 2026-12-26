#pragma once
#include "remote_runtime.hpp"
#include "direct_device.hpp"
#include "remote_dialogs.hpp"
#include "remote_window_ui.hpp"
#include "remote_consent.hpp"
#include "desktop_session.hpp"
#include "sharing_worker.hpp"
#include "remote_input_feedback.hpp"
#include "ui_preferences.hpp"
#include "remote_process.hpp"
#include "display_layout.hpp"
#include <shellapi.h>
#include <commctrl.h>
#include <windowsx.h>
#include "remote_input.hpp"
#include "remote_inventory.hpp"
#include "remote_video_profile.hpp"
#include "remote_viewer_session.hpp"
#include <mutex>
#include <bit>
#include <future>
#include "netgo_remote.h"
#include "netgo_remote_client.h"
#include <imm.h>
#include <uxtheme.h>
#include "remote_session_menu.hpp"
#include "remote_files.hpp"
#include "protocol_text.hpp"
#include <utility>
#include <vector>

namespace netgo::desktop {
// A window owns its workers, dialogs and presentation state. Callbacks are
// joined before destruction; no process-global mutable remote UI state remains.
class RemoteWindow {
video::MediaRuntime media;
static constexpr UINT update = WM_APP + 51, ask = WM_APP + 52, done = WM_APP + 53, eventMessage = WM_APP + 54;
static constexpr UINT sharingDone = WM_APP + 55, sharingUpdate = WM_APP + 56;
HWND window = nullptr, list = nullptr, connectButton = nullptr, hostButton = nullptr, stopButton = nullptr,
     notice = nullptr;
HWND refreshButton = nullptr, moreButton = nullptr, permissions = nullptr, mapping = nullptr, fullButton = nullptr;
uint32_t requested = NG_REMOTE_VIEW;
static constexpr UINT_PTR retryTimer = 31, expiryTimer = 32;
std::chrono::steady_clock::time_point retryUntil{};
bool watchesDesktop = false;
std::string windowOwner;
uint64_t windowGeneration{};
HWND unattendedOption = nullptr, exchangeButton = nullptr;
HWND qualityOption = nullptr, sharingNotice = nullptr;
desktop::SharingWorker sharing;
std::unique_ptr<desktop::DirectDevice> directDevice;
HWND bindAddress = nullptr, deviceCode = nullptr, copyCode = nullptr, sessionOptions = nullptr;
bool pauseInput = false;
std::atomic_bool muteAudio = false;
std::string field(HWND control);
const wchar_t *windowTitle();
bool background = false;
std::vector<Json> commands;
std::vector<std::string> remoteFiles;
bool fullscreen = false;
WINDOWPLACEMENT placement{};
LONG_PTR windowStyle = 0;
UINT dpi = 96;
desktop::remote_ui::Theme theme;
std::string selectedID, nextAfter;
int scale(int value);
void updateFont();
std::atomic_bool busy = false, closing = false, receiving = false;
remote::ViewerSession viewing;
std::thread worker;
std::mutex mutex;
std::shared_ptr<const desktop::Frame> frame;
enum class Repaint { none, image, viewport };
Repaint pendingPaint = Repaint::none; // protected by mutex, coalesced with the latest frame
std::atomic_bool updatePending = false;
void postUpdate();
std::string status, site;
bool statusChanged = false; // protected by mutex, independent of frame notifications
Json hosts = Json::array();
netgo::remote::InputQueue inputs;
bool listing = false, composing = false, releasingCapture = false;
using Consent = desktop::ConsentRequest;
void postStatus(std::string value);
desktop::remote_ui::Layout windowLayout();
void layout();
desktop::layout::Rect imageRect();
bool inputEnabled();
Json selectedHost();
void showPermissions(uint32_t mask);
void selectionChanged(bool explain);
void showWindowControls(bool show);
bool fitMonitor();
void restoreWindow();
// Capture belongs to the UI thread even after the session loses input rights.
void releaseLocalCapture();
void resetInput();
void toggleFullscreen();
void enableUnattended();
void stop();
void queue(Json value);
void sharingStatus(std::string value);
uint32_t requestConsent(const std::string &user, uint32_t caps, int64_t *expires);
void syncSharing(bool resetChoice = false);
void changeSharing(video::MediaRuntime &media, bool disable);
desktop::ViewerCallbacks viewerCallbacks(uint64_t version);
void startViewer(video::MediaRuntime &media, const std::string &id, uint32_t caps);
void refresh(bool more = false);
void submit(uint64_t token, Json command);
void exchangeMenu(bool options = false);
void manageDirectGrant(HWND owner);
void refreshAddresses();
void cancelResumeWait();
void tryResume(video::MediaRuntime &media);
static LRESULT CALLBACK dispatch(HWND h, UINT m, WPARAM w, LPARAM l);
LRESULT proc(HWND h, UINT m, WPARAM w, LPARAM l);
void finish();
// Workers borrow the window's runtime. Stop them before MF shutdown, including on exceptions.
public:
    RemoteWindow() = default;
~RemoteWindow();
int run(HINSTANCE instance, int show, const std::wstring &siteValue, bool directMode, bool resume);
};
}
