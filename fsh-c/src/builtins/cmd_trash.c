#include "builtins/builtin.h"

#include "fileops/trash_viewer.h"

#include <stdio.h>
#include <unistd.h>

int cmd_trash(int argc, char **args, int *exit_code) {
    (void)argc;
    (void)args;
    if (!isatty(STDIN_FILENO) || !isatty(STDOUT_FILENO)) {
        printf("fsh: trash: requires an interactive terminal\n");
        *exit_code = 1;
        return 1;
    }
    trash_viewer_show();
    *exit_code = 0;
    return 1;
}
