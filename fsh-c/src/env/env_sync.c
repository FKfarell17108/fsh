#include "env/env_sync.h"
#include "util/strbuf.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static long long monotonic_millis(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void merge_path(const char *shell_path) {
    const char *current_path = getenv("PATH");
    if (!current_path || !*current_path) {
        setenv("PATH", shell_path, 1);
        return;
    }

    StrBuf sb;
    strbuf_init(&sb);

    const char *inputs[2] = { shell_path, current_path };
    for (int i = 0; i < 2; i++) {
        if (!inputs[i]) continue;
        char *copy = strdup(inputs[i]);
        if (!copy) continue;

        char *saveptr = NULL;
        char *seg = strtok_r(copy, ":", &saveptr);
        while (seg) {
            if (*seg) {
                int found = 0;
                if (sb.length > 0) {
                    char *sb_copy = strdup(sb.data);
                    if (sb_copy) {
                        char *s2 = NULL;
                        char *existing = strtok_r(sb_copy, ":", &s2);
                        while (existing) {
                            if (strcmp(existing, seg) == 0) {
                                found = 1;
                                break;
                            }
                            existing = strtok_r(NULL, ":", &s2);
                        }
                        free(sb_copy);
                    }
                }
                if (!found) {
                    if (sb.length > 0) {
                        strbuf_push_char(&sb, ':');
                    }
                    strbuf_push_str(&sb, seg);
                }
            }
            seg = strtok_r(NULL, ":", &saveptr);
        }
        free(copy);
    }

    if (sb.length > 0) {
        setenv("PATH", sb.data, 1);
    }
    strbuf_free(&sb);
}

void env_sync_from_login_shell(void) {
    const char *shell = getenv("SHELL");
    if (!shell || !*shell) {
        shell = "/bin/sh";
    }

    int pipefd[2];
    if (pipe(pipefd) != 0) {
        return;
    }

    pid_t pid = fork();
    if (pid < 0) {
        close(pipefd[0]);
        close(pipefd[1]);
        return;
    }

    if (pid == 0) {
        close(pipefd[0]);
        dup2(pipefd[1], STDOUT_FILENO);
        close(pipefd[1]);

        int devnull = open("/dev/null", O_RDWR);
        if (devnull >= 0) {
            dup2(devnull, STDIN_FILENO);
            dup2(devnull, STDERR_FILENO);
            close(devnull);
        }

        char *argv[] = { (char *)shell, "-l", "-c", "env", NULL };
        execvp(argv[0], argv);
        _exit(127);
    }

    close(pipefd[1]);

    StrBuf sb;
    strbuf_init(&sb);

    long long deadline = monotonic_millis() + 2000;
    int timed_out = 0;
    char chunk[4096];

    for (;;) {
        long long now = monotonic_millis();
        long long remaining = deadline - now;
        if (remaining <= 0) {
            timed_out = 1;
            break;
        }

        struct pollfd pfd;
        pfd.fd = pipefd[0];
        pfd.events = POLLIN;
        pfd.revents = 0;

        int ret = poll(&pfd, 1, (int)remaining);
        if (ret < 0) {
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        if (ret == 0) {
            timed_out = 1;
            break;
        }

        if (pfd.revents & (POLLIN | POLLHUP | POLLERR)) {
            ssize_t n = read(pipefd[0], chunk, sizeof(chunk) - 1);
            if (n <= 0) {
                break;
            }
            chunk[n] = '\0';
            strbuf_push_str(&sb, chunk);
        }
    }

    if (timed_out) {
        kill(pid, SIGKILL);
        close(pipefd[0]);
        waitpid(pid, NULL, 0);
        strbuf_free(&sb);
        return;
    }

    close(pipefd[0]);
    waitpid(pid, NULL, 0);

    if (sb.length == 0) {
        strbuf_free(&sb);
        return;
    }

    char *saveptr = NULL;
    char *line = strtok_r(sb.data, "\n", &saveptr);
    while (line) {
        size_t llen = strlen(line);
        if (llen > 0 && line[llen - 1] == '\r') {
            line[llen - 1] = '\0';
        }

        char *eq = strchr(line, '=');
        if (eq && eq != line) {
            *eq = '\0';
            const char *key = line;
            const char *val = eq + 1;

            if (strcmp(key, "_") != 0 &&
                strcmp(key, "PWD") != 0 &&
                strcmp(key, "SHLVL") != 0 &&
                strcmp(key, "FSH_IN_SHELL") != 0) {
                if (strcmp(key, "PATH") == 0) {
                    merge_path(val);
                } else if (!getenv(key)) {
                    setenv(key, val, 1);
                }
            }
        }
        line = strtok_r(NULL, "\n", &saveptr);
    }

    strbuf_free(&sb);
}
