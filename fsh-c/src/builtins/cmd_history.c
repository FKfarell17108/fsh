#include "builtins/builtin.h"

#include "fileops/general_history_viewer.h"

#include <stdio.h>
#include <unistd.h>

int cmd_history(int argc, char **args, int *exit_code) {
    (void)argc;
    (void)args;
    if (!isatty(STDIN_FILENO) || !isatty(STDOUT_FILENO)) {
        printf("fsh: history: requires an interactive terminal\n");
        *exit_code = 1;
        return 1;
    }
    general_history_viewer_show();
    *exit_code = 0;
    return 1;
}
