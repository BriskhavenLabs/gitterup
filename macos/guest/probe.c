// One-way check inside a disposable macOS guest. Accepts no commands or paths.
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/vsock.h>
#include <fcntl.h>
#include <membership.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

const char *build_sample(void);

static int standard_user(void) {
    uuid_t user, administrators;
    int member = 1;
    return getuid() >= 501 && getuid() == geteuid() &&
           mbr_uid_to_uuid(getuid(), user) == 0 &&
           mbr_gid_to_uuid(80, administrators) == 0 &&
           mbr_check_membership(user, administrators, &member) == 0 && !member;
}

static int workspace(void) {
    char path[] = "/private/tmp/gitterup.XXXXXXXX";
    if (!mkdtemp(path)) return 0;
    int dir = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
    if (dir < 0) {
        rmdir(path);
        return 0;
    }
    int file = openat(dir, "sample", O_CREAT | O_EXCL | O_RDWR | O_NOFOLLOW, 0600);
    char data[2] = {0};
    int ok = file >= 0 && write(file, "ok", 2) == 2 &&
             pread(file, data, 2, 0) == 2 && !memcmp(data, "ok", 2);
    if (file >= 0) {
        if (close(file)) ok = 0;
        if (unlinkat(dir, "sample", 0)) ok = 0;
    }
    close(dir);
    return rmdir(path) == 0 && ok;
}

// Run once at startup under a dedicated standard account. No arguments.
// Exit zero only after delivering the success message to this guest's host.
int main(void) {
    umask(077);
    signal(SIGPIPE, SIG_IGN);
    alarm(105);
    const char *message = !standard_user() ? "user" : !workspace() ? "disk" : build_sample();
    struct sockaddr_vm host = {
        .svm_len = sizeof(host), .svm_family = AF_VSOCK,
        .svm_port = 5789, .svm_cid = VMADDR_CID_HOST
    };
    for (int i = 0; i < 30; ++i) {
        int fd = socket(AF_VSOCK, SOCK_STREAM, 0);
        if (fd < 0) return 1;
        int sent = !connect(fd, (struct sockaddr *)&host, sizeof(host)) &&
                   write(fd, message, 4) == 4;
        close(fd);
        if (sent) return strcmp(message, "made") && strcmp(message, "none");
        sleep(2);
    }
    return 1;
}
