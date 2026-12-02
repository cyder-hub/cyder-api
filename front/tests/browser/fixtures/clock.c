// Linux-only test process clock. LD_PRELOAD applies to the disposable gateway;
// Node/Chrome and every monotonic clock keep real time. No product config hook.
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

static long long offset_ms(void) {
    const char *path = getenv("CYDER_TEST_CLOCK_OFFSET_FILE");
    if (!path) return 0;
    int fd = syscall(SYS_openat, AT_FDCWD, path, O_RDONLY | O_CLOEXEC, 0);
    if (fd < 0) return 0;
    char buffer[64];
    long count = syscall(SYS_read, fd, buffer, sizeof(buffer) - 1);
    syscall(SYS_close, fd);
    if (count <= 0) return 0;
    buffer[count] = 0;
    return strtoll(buffer, NULL, 10);
}

int clock_gettime(clockid_t clock, struct timespec *value) {
    int result = syscall(SYS_clock_gettime, clock, value);
    if (result == 0 && (clock == CLOCK_REALTIME || clock == CLOCK_REALTIME_COARSE)) {
        long long offset = offset_ms();
        value->tv_sec += offset / 1000;
        value->tv_nsec += (offset % 1000) * 1000000;
        if (value->tv_nsec < 0) { value->tv_sec--; value->tv_nsec += 1000000000; }
        if (value->tv_nsec >= 1000000000) { value->tv_sec++; value->tv_nsec -= 1000000000; }
    }
    return result;
}

int gettimeofday(struct timeval *value, void *zone) {
    int result = syscall(SYS_gettimeofday, value, zone);
    if (result == 0) {
        long long offset = offset_ms();
        value->tv_sec += offset / 1000;
        value->tv_usec += (offset % 1000) * 1000;
        if (value->tv_usec < 0) { value->tv_sec--; value->tv_usec += 1000000; }
        if (value->tv_usec >= 1000000) { value->tv_sec++; value->tv_usec -= 1000000; }
    }
    return result;
}

time_t time(time_t *value) {
    struct timespec now;
    if (clock_gettime(CLOCK_REALTIME, &now) != 0) return (time_t)-1;
    if (value) *value = now.tv_sec;
    return now.tv_sec;
}
