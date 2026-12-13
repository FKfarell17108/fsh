#include "builtins/builtin.h"

#include "input/line_editor.h"
#include "search/search.h"

#include <stdio.h>
#include <unistd.h>

int cmd_search(int argc, char **args, int *exit_code) {
    (void)argc;
    (void)args;
    if (!isatty(STDIN_FILENO) || !isatty(STDOUT_FILENO)) {
        printf("fsh: search: requires an interactive terminal\n");
        *exit_code = 1;
        return 1;
    }

    SearchSessionResult sr = search_show();
    if (sr.has_result) {
        line_editor_set_initial(sr.value);
    }

    *exit_code = 0;
    return 1;
}
