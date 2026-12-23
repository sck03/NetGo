#include "entry.hpp"

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR args, int show) {
    const std::wstring_view command(args);
    if (command == L"--version") {
        const auto text = netgo::Json{{"version", netgo::appVersion}, {"platform", "windows"},
                                      {"arch", "amd64"}, {"product", "remote"}}.dump() + "\n";
        DWORD n{};
        return WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text.data(), DWORD(text.size()), &n, nullptr)
                && n == text.size() ? 0 : 1;
    }
    if (!command.empty() && command != L"--direct-resume") return 2;
    return remoteMain(instance, show, {}, true, !command.empty());
}
