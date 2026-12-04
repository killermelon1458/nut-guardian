/* Re-audit storage fault shim (independent of tests/storage_fault.c).
 * While the file named by REAUDIT_FSYNC_TRIGGER exists, fsync/fdatasync either
 *   REAUDIT_FSYNC_MODE=block : block until the trigger file is removed
 *   REAUDIT_FSYNC_MODE=eio   : fail with EIO
 *   REAUDIT_FSYNC_MODE=delay : sleep REAUDIT_FSYNC_DELAY_MS then succeed
 * Only processes started with LD_PRELOAD pointing here are affected. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int fault(void) {
    const char *trigger = getenv("REAUDIT_FSYNC_TRIGGER");
    const char *mode = getenv("REAUDIT_FSYNC_MODE");
    if (!trigger || !mode || access(trigger, F_OK) != 0) return 0;
    if (strcmp(mode, "eio") == 0) { errno = EIO; return -1; }
    if (strcmp(mode, "delay") == 0) {
        const char *d = getenv("REAUDIT_FSYNC_DELAY_MS");
        long ms = d ? atol(d) : 1000;
        struct timespec ts = { ms / 1000, (ms % 1000) * 1000000L };
        nanosleep(&ts, NULL);
        return 0;
    }
    while (access(trigger, F_OK) == 0) {
        struct timespec ts = { 0, 100000000L };
        nanosleep(&ts, NULL);
    }
    return 0;
}

int fsync(int fd) {
    static int (*real)(int);
    if (!real) real = dlsym(RTLD_NEXT, "fsync");
    if (fault() < 0) return -1;
    return real(fd);
}

int fdatasync(int fd) {
    static int (*real)(int);
    if (!real) real = dlsym(RTLD_NEXT, "fdatasync");
    if (fault() < 0) return -1;
    return real(fd);
}
