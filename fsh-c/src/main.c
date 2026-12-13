#include "builtins/cmd_neofetch.h"
#include "core/ast.h"
#include "core/executor.h"
#include "core/parser.h"
#include "env/alias.h"
#include "env/env_sync.h"
#include "env/fshrc.h"
#include "fileops/activity_log.h"
#include "input/history.h"
#include "input/line_editor.h"
#include "platform/platform.h"
#include "prompt/prompt.h"

#include <ctype.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void handle_sigint(int sig) {
    (void)sig;
}

static int is_started_from_other_shell(const char *inherited_fsh_in_shell) {
    if (inherited_fsh_in_shell && strcmp(inherited_fsh_in_shell, "true") == 0) {
        return 1;
    }

    pid_t ppid = getppid();
    if (ppid <= 1) {
        return 0;
    }

    char path[64];
    snprintf(path, sizeof(path), "/proc/%d/comm", (int)ppid);
    FILE *f = fopen(path, "r");
    if (!f) {
        return 0;
    }

    char comm[256] = {0};
    if (fgets(comm, sizeof(comm), f)) {
        size_t len = strlen(comm);
        while (len > 0 && (comm[len - 1] == '\n' || comm[len - 1] == '\r' || comm[len - 1] == ' ')) {
            comm[--len] = '\0';
        }
    }
    fclose(f);

    static const char *const shells[] = {
        "bash", "zsh", "fish", "sh", "dash", "ksh", "csh", "tcsh", "fsh"
    };
    for (size_t i = 0; i < sizeof(shells) / sizeof(shells[0]); i++) {
        if (strcmp(comm, shells[i]) == 0) {
            return 1;
        }
    }

    return 0;
}

static void print_banner(void) {
    printf("\n\033[1m FSH (FK Shell) - C Edition\033[0m\n\n");
    printf(" \033[36mDeveloper\033[0m  Farell Kurniawan\n");
    printf(" \033[36mVersion\033[0m    v0.1.0\n\n");
    printf("\033[90m Type 'helps' to see available commands or 'fshrc' for config.\033[0m\n\n");
}

int main(void) {
    const char *inherited_fsh = getenv("FSH_IN_SHELL");
    int from_other_shell = is_started_from_other_shell(inherited_fsh);

    setenv("FSH_IN_SHELL", "true", 1);
    signal(SIGINT, handle_sigint);

    env_sync_from_login_shell();
    fshrc_load();
    history_load();
    activity_log_load();
    atexit(history_save);

    if (!from_other_shell && isatty(STDIN_FILENO)) {
        if (neofetch_is_enabled()) {
            neofetch_print();
        } else {
            print_banner();
        }
    }

    for (;;) {
        platform_reap_background();

        char *prompt = prompt_build();
        char *line = line_editor_read(prompt);
        free(prompt);

        if (!line) {
            printf("\n");
            break;
        }

        if (line[0] == '\0') {
            free(line);
            continue;
        }

        history_add(line);
        history_save();

        char *expanded = alias_expand_line(line);

        Statement *stmt = parser_parse(expanded);
        free(expanded);

        if (stmt) {
            log_event("command", line, "");
            executor_run(stmt);
            statement_free(stmt);
        }

        free(line);
    }

    return 0;
}
