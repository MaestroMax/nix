//VC: usage: lock-cycle DIRECTORY [cycles] ; microseconds per lock/unlock of a new path, for different ways to mark the file stale
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

enum marker { WRITE_BYTE, EXTEND_WITH_TRUNCATE, LEASE_THEN_WRITE, NO_MARKER, MARKER_COUNT };
static const char * names[] = {"write 1 byte (nix)", "ftruncate to 1", "skip if lease granted", "no marker (unsafe)"};

//VC: monotonic time in microseconds
static double now(void)
{
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    return time.tv_sec * 1e6 + time.tv_nsec / 1e3;
}

//VC: stop on the first failed call, so that a failure cannot look fast
static void require(int condition, const char * what)
{
    if (!condition) {
        perror(what);
        exit(1);
    }
}

//VC: the calls of lockPaths and unlock for one path; adds the time of each step to steps
static void cycle(const char * path, enum marker marker, double * steps)
{
    struct stat status;
    double t0 = now();
    int file = open(path, O_CLOEXEC | O_RDWR | O_CREAT, 0600);
    require(file >= 0, "open");
    double t1 = now();
    require(flock(file, LOCK_EX | LOCK_NB) == 0, "flock");
    require(fstat(file, &status) == 0 && status.st_size == 0, "fstat");
    double t2 = now();
    require(unlink(path) == 0, "unlink");
    double t3 = now();
    if (marker == EXTEND_WITH_TRUNCATE)
        require(ftruncate(file, 1) == 0, "ftruncate");
    else if (marker == WRITE_BYTE || (marker == LEASE_THEN_WRITE && fcntl(file, F_SETLEASE, F_WRLCK) != 0))
        require(write(file, "d", 1) == 1, "write");
    double t4 = now();
    require(close(file) == 0, "close");
    double t5 = now();
    double parts[] = {t1 - t0, t2 - t1, t3 - t2, t4 - t3, t5 - t4};
    for (int i = 0; i < 5; ++i)
        steps[i] += parts[i];
}

int main(int count, char ** arguments)
{
    int cycles = count > 2 ? atoi(arguments[2]) : 5000, rounds = 20;
    require(chdir(arguments[1]) == 0, "chdir");
    double steps[MARKER_COUNT][5] = {0};
    char path[64];
    for (int round = 0; round < rounds; ++round)
        for (int offset = 0; offset < MARKER_COUNT; ++offset) {
            int marker = (round + offset) % MARKER_COUNT;
            for (int i = 0; i < cycles / rounds; ++i) {
                snprintf(path, sizeof path, "%032d-example.drv.lock", i);
                cycle(path, marker, steps[marker]);
            }
        }
    printf("%-24s %7s %7s %7s %7s %7s %7s\n", "us per lock", "open", "lock", "unlink", "marker", "close", "total");
    for (int marker = 0; marker < MARKER_COUNT; ++marker) {
        double total = 0;
        printf("%-24s", names[marker]);
        for (int i = 0; i < 5; ++i) {
            total += steps[marker][i];
            printf(" %7.2f", steps[marker][i] / cycles);
        }
        printf(" %7.2f\n", total / cycles);
    }
}
