/* Used only by isolated integration tests. Never preload into a host service.
 * Hides any real Guardian broker socket so that a test daemon with live host
 * shutdown requested cannot contact the host running the tests. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>

int connect(int fd, const struct sockaddr *address, socklen_t length) {
    int (*real)(int, const struct sockaddr *, socklen_t) = dlsym(RTLD_NEXT, "connect");
    static const char prefix[] = "/run/nut-guardian-";
    if (address && address->sa_family == AF_UNIX &&
        !strncmp(((const struct sockaddr_un *)address)->sun_path, prefix, sizeof prefix - 1)) {
        errno = ENOENT;
        return -1;
    }
    return real(fd, address, length);
}
