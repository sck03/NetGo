#include "NetGoApple.h"
#include <cstring>
#include <sys/socket.h>
#include <unistd.h>

extern "C" int32_t ng_apple_tunnel_descriptor(char *name, size_t capacity) {
    constexpr size_t nameSize = 32;
    if (!name || capacity < nameSize) return -1;

    // Darwin control socket constants omitted from some iOS SDK headers.
    constexpr int controlProtocol = 2; // SYSPROTO_CONTROL
    constexpr int interfaceName = 2;   // UTUN_OPT_IFNAME
    for (int fd = 0; fd < 1024; ++fd) {
        char current[nameSize]{};
        socklen_t size = sizeof(current);
        if (getsockopt(fd, controlProtocol, interfaceName, current, &size) != 0 || size < 4 ||
            std::strncmp(current, "utun", 4) != 0) {
            continue;
        }
        const int copy = dup(fd);
        if (copy < 0) continue;
        current[sizeof(current) - 1] = '\0';
        std::memcpy(name, current, std::strlen(current) + 1);
        return copy;
    }
    return -1;
}
