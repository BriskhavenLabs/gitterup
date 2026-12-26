// Local test only. Never run the guest installer or contact a virtual socket.
#include "guest/build.c"
#include <string.h>

// Take no arguments. Return nonzero if a wrong exit code passes, a missing
// executable passes, or either real compile and execution attempt fails.
int main(void) {
    umask(077);
    char *wrong[] = {"/usr/bin/false", NULL};
    char *missing[] = {"/dev/null/absent", NULL};
    if (run_fixed(wrong, "/private/tmp", 0) || run_fixed(missing, "/private/tmp", 0)) return 1;
    for (int i = 0; i < 2; ++i) {
        const char *result = build_sample();
        if (strcmp(result, "made")) {
            fprintf(stderr, "Unexpected build response: %s\n", result);
            return 1;
        }
    }
    puts("Two native sample builds, expected exits, error handling and cleanup passed.");
    return 0;
}
