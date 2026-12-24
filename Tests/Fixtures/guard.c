/* Loaded into the yonda that Scripts/integration-test.sh has stop a server. The test may run on
 * a machine somebody works on: whatever yonda chooses, only the test's own processes, which are
 * in the group YONDA_TEST_GROUP, are signalled. Any other is noted in YONDA_TEST_GUARD. */
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static void note(const char *what, int pid) {
    const char *path = getenv("YONDA_TEST_GUARD");
    FILE *file = path ? fopen(path, "a") : NULL;
    if (!file) abort();
    fprintf(file, "%s %d\n", what, pid);
    fclose(file);
}

__attribute__((constructor)) static void loaded(void) { note("loaded", getpid()); }

static int guarded(pid_t pid, int signal) {
    const char *group = getenv("YONDA_TEST_GROUP");
    if (pid > 1 && group && atoi(group) > 1 && getpgid(pid) == atoi(group)) return kill(pid, signal);
    note("refused", pid);
    errno = EPERM;
    return -1;
}

__attribute__((used, section("__DATA,__interpose"))) static struct {
    const void *with, *of;
} interposed = {(const void *)guarded, (const void *)kill};
