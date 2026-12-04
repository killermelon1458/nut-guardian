/* LD_PRELOAD shim for the audit: while the file named by AUDIT_FSYNC_TRIGGER
 * exists, every fsync/fdatasync sleeps AUDIT_FSYNC_DELAY_MS first. Models a
 * stalled or slow storage device without touching real storage. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdlib.h>
#include <unistd.h>

static void stall(void) {
    const char *trigger = getenv("AUDIT_FSYNC_TRIGGER");
    const char *delay = getenv("AUDIT_FSYNC_DELAY_MS");
    if (trigger && access(trigger, F_OK) == 0)
        usleep((useconds_t)(delay ? atoi(delay) : 8000) * 1000);
}
int fsync(int fd) {
    static int (*real)(int);
    if (!real) real = (int (*)(int))dlsym(RTLD_NEXT, "fsync");
    stall();
    return real(fd);
}
int fdatasync(int fd) {
    static int (*real)(int);
    if (!real) real = (int (*)(int))dlsym(RTLD_NEXT, "fdatasync");
    stall();
    return real(fd);
}
