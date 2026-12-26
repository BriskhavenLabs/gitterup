// Offline build probe for a dedicated guest. No input from a repository, host
// or shell. Only the fixed source below is compiled and run.
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#define TOOLS "/Library/Developer/CommandLineTools"
#define COMPILER TOOLS "/usr/bin/clang"
#define SDK TOOLS "/SDKs/MacOSX.sdk"

static int run_fixed(char *const args[], const char *folder, int expected) {
    char home[PATH_MAX], temporary[PATH_MAX];
    if (snprintf(home, sizeof(home), "HOME=%s", folder) >= (int)sizeof(home) ||
        snprintf(temporary, sizeof(temporary), "TMPDIR=%s", folder) >= (int)sizeof(temporary))
        return 0;
    char *env[] = {"PATH=/usr/bin:/bin", home, temporary, NULL};
    posix_spawn_file_actions_t actions;
    if (posix_spawn_file_actions_init(&actions)) return 0;
    pid_t pid;
    int failed = posix_spawn_file_actions_addchdir_np(&actions, folder) ||
                 posix_spawn(&pid, args[0], &actions, NULL, args, env);
    posix_spawn_file_actions_destroy(&actions);
    if (failed) return 0;
    int status;
    for (int tick = 0; tick < 300; ++tick) {
        pid_t result = waitpid(pid, &status, WNOHANG);
        if (result == pid) return WIFEXITED(status) && WEXITSTATUS(status) == expected;
        if (result < 0 && errno != EINTR) return 0;
        usleep(50000);
    }
    kill(pid, SIGKILL);
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
    return 0;
}

// Take no input. Return a four-byte status for missing tools, workspace
// failure, failed compilation/execution or a successful build and cleanup.
const char *build_sample(void) {
    if (access(COMPILER, X_OK) || access(SDK, X_OK)) return "none";
    char folder[] = "/private/tmp/gitterup-build.XXXXXXXX";
    if (!mkdtemp(folder)) return "disk";
    int dir = open(folder, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dir < 0) {
        rmdir(folder);
        return "disk";
    }
    const char source[] = "int main(void) { return 6 * 7; }\n";
    int file = openat(dir, "sample.c", O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);
    int written = file >= 0 && write(file, source, sizeof(source)-1) == sizeof(source)-1;
    if (file >= 0 && close(file)) written = 0;
    char *compile[] = {COMPILER, "-isysroot", SDK, "-arch", "arm64", "-fno-modules",
                       "sample.c", "-o", "sample", NULL};
    char binary[PATH_MAX];
    snprintf(binary, sizeof(binary), "%s/sample", folder);
    char *execute[] = {binary, NULL};
    int passed = written && run_fixed(compile, folder, 0) && run_fixed(execute, folder, 42);
    unlinkat(dir, "sample", 0);
    unlinkat(dir, "sample.c", 0);
    close(dir);
    if (rmdir(folder) || !written) return "disk";
    return passed ? "made" : "fail";
}
