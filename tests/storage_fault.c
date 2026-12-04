/* Used only by isolated integration tests. Never preload into a host service. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int fault(void) {
    const char *trigger = getenv("GUARDIAN_TEST_STORAGE_TRIGGER");
    const char *mode = getenv("GUARDIAN_TEST_STORAGE_MODE");
    if (!trigger || !mode || access(trigger, F_OK) != 0) return 0;
    if (!strcmp(mode, "block")) for (;;) pause();
    errno = EIO;
    return -1;
}

int fsync(int fd) {
    int (*real)(int) = dlsym(RTLD_NEXT, "fsync");
    return fault() ? -1 : real(fd);
}
int fdatasync(int fd) {
    int (*real)(int) = dlsym(RTLD_NEXT, "fdatasync");
    return fault() ? -1 : real(fd);
}
