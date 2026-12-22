//VC: usage: inode DIRECTORY COUNT lock|nolock|keeplock ; replays the file system part of adding COUNT .drv files
//VC: lock: create+unlink one .lock per file, as nix does. nolock: files only. keeplock: create .lock files, unlink them all at the end
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e6 + t.tv_nsec / 1e3; }
int main(int argc, char ** argv)
{
    int count = atoi(argv[2]), use_lock = strcmp(argv[3], "nolock"), keep = !strcmp(argv[3], "keeplock");
    char path[4096], lock[4096], data[2500];
    memset(data, 'x', sizeof data);
    double create_file = 0, create_lock = 0, unlink_lock = 0, write_file = 0, first = 0, last = 0;
    for (int i = 0; i < count; i++) {
        snprintf(path, sizeof path, "%s/%08x-package.drv", argv[1], i * 2654435761u);
        snprintf(lock, sizeof lock, "%s.lock", path);
        int lock_fd = -1;
        if (use_lock) {
            double a = now();
            lock_fd = open(lock, O_CLOEXEC | O_RDWR | O_CREAT, 0600);
            create_lock += now() - a;
        }
        double a = now();
        int fd = open(path, O_CLOEXEC | O_WRONLY | O_CREAT | O_EXCL, 0666);
        double took = now() - a;
        create_file += took;
        if (i < count / 10) first += took;
        if (i >= count - count / 10) last += took;
        a = now();
        if (write(fd, data, sizeof data) < 0) return 1;
        write_file += now() - a;
        fchmod(fd, 0444);
        close(fd);
        if (use_lock) {
            a = now();
            if (!keep) { unlink(lock); if (write(lock_fd, "d", 1) < 0) return 1; }
            close(lock_fd);
            unlink_lock += now() - a;
        }
    }
    if (keep) for (int i = 0; i < count; i++) {
        snprintf(lock, sizeof lock, "%s/%08x-package.drv.lock", argv[1], i * 2654435761u);
        unlink(lock);
    }
    printf("%-8s create file %6.1f us (first tenth %6.1f, last tenth %6.1f)  create lock %6.1f  write %5.1f  unlink+close lock %5.1f\n",
           argv[3], create_file / count, first / (count / 10), last / (count / 10), create_lock / count, write_file / count, unlink_lock / count);
}
