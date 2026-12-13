#include "browser/interactive_browser.h"

#include "bookmarks/bookmark_picker.h"
#include "bookmarks/bookmarks.h"
#include "fileops/file_ops.h"
#include "fileops/file_ops_log_viewer.h"
#include "fileops/trash.h"
#include "platform/platform.h"
#include "preview/preview.h"
#include "prompt/git_info.h"
#include "sort/sort.h"
#include "tui/tui.h"
#include "util/strbuf.h"

#include <ctype.h>
#include <dirent.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <unistd.h>

typedef struct {
    char name[1024];
    int is_dir;
    int hidden;
    long long size;
    long long mtime_ms;
} BrowserEntry;

typedef struct {
    char path[4096];
    int idx;
    int scroll_top;
} BrowseStackFrame;

typedef struct {
    char cwd[4096];
    BrowseMode mode;
    LsSort sort;
    int show_hidden;
    BrowserEntry *entries;
    size_t entry_count;
    size_t sel_index;
    int *selected;
    size_t select_count;
    PreviewPref preview_pref;
    int preview_visible;
    PreviewState preview;
    BrowseStackFrame browse_stack[32];
    size_t browse_stack_len;
    char search_query[256];
    int search_active;
    char status_msg[256];
    long long status_until;
    GitFileEntry *git_entries;
    size_t git_entry_count;
    int num_cols;
    int num_rows;
} BrowserState;

static long long now_millis(void) {
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return (long long)tv.tv_sec * 1000 + tv.tv_usec / 1000;
}

static void set_status(BrowserState *st, const char *msg) {
    snprintf(st->status_msg, sizeof(st->status_msg), "%s", msg);
    st->status_until = now_millis() + 2500;
}

static int fuzzy_match(const char *query, const char *target) {
    if (query[0] == '\0') {
        return 1;
    }
    size_t qi = 0;
    size_t ti = 0;
    size_t qlen = strlen(query);
    size_t tlen = strlen(target);
    while (qi < qlen && ti < tlen) {
        if (tolower((unsigned char)query[qi]) == tolower((unsigned char)target[ti])) {
            qi++;
        }
        ti++;
    }
    return qi == qlen;
}

static const char *const BROWSER_SKIP_DIRS[] = {
    "node_modules", ".git", ".svn", "dist", "build", "out", ".next", "__pycache__", ".cache",
};
#define BROWSER_SKIP_DIRS_COUNT (sizeof(BROWSER_SKIP_DIRS) / sizeof(BROWSER_SKIP_DIRS[0]))
#define BROWSER_SEARCH_MAX_DEPTH 4
#define BROWSER_SEARCH_MAX_RESULTS 200

static int is_skip_dir(const char *name) {
    for (size_t i = 0; i < BROWSER_SKIP_DIRS_COUNT; i++) {
        if (strcmp(name, BROWSER_SKIP_DIRS[i]) == 0) {
            return 1;
        }
    }
    return 0;
}

static int dirent_name_cmp(const struct dirent **a, const struct dirent **b) {
    return strcmp((*a)->d_name, (*b)->d_name);
}

/* Depth-first walk like fsh-typescript scanRecursive(): names starting with '.'
 * are skipped, SKIP dirs are listed but not descended into, and only the entry
 * name (not the relative path) is fuzzy-matched. */
static void scan_recursive(const BrowserState *st, const char *dir, int depth, BrowserEntry **entries,
                           size_t *count, size_t *capacity) {
    if (depth > BROWSER_SEARCH_MAX_DEPTH || *count >= BROWSER_SEARCH_MAX_RESULTS) {
        return;
    }
    struct dirent **list = NULL;
    int n = scandir(dir, &list, NULL, dirent_name_cmp);
    if (n < 0) {
        return;
    }
    size_t cwd_len = strlen(st->cwd);
    for (int i = 0; i < n; i++) {
        struct dirent *entry = list[i];
        if (*count >= BROWSER_SEARCH_MAX_RESULTS || entry->d_name[0] == '.') {
            continue;
        }
        char full[4096];
        snprintf(full, sizeof(full), "%s/%s", dir, entry->d_name);

        int is_dir = 0;
#ifdef _DIRENT_HAVE_D_TYPE
        if (entry->d_type == DT_DIR) {
            is_dir = 1;
        } else if (entry->d_type == DT_LNK || entry->d_type == DT_UNKNOWN) {
            struct stat s;
            is_dir = stat(full, &s) == 0 && S_ISDIR(s.st_mode);
        }
#else
        struct stat s;
        is_dir = stat(full, &s) == 0 && S_ISDIR(s.st_mode);
#endif

        const char *rel = full;
        if (strncmp(full, st->cwd, cwd_len) == 0) {
            rel = full + cwd_len;
            while (*rel == '/') {
                rel++;
            }
        }

        if (fuzzy_match(st->search_query, entry->d_name) && (st->mode != BROWSE_MODE_DIR || is_dir)) {
            if (*count == *capacity) {
                *capacity = *capacity ? *capacity * 2 : 64;
                *entries = realloc(*entries, *capacity * sizeof(BrowserEntry));
            }
            BrowserEntry *be = &(*entries)[*count];
            snprintf(be->name, sizeof(be->name), "%s", rel);
            be->is_dir = is_dir;
            be->hidden = 0;
            be->size = 0;
            be->mtime_ms = 0;
            (*count)++;
        }

        if (is_dir && !is_skip_dir(entry->d_name)) {
            scan_recursive(st, full, depth + 1, entries, count, capacity);
        }
    }
    for (int i = 0; i < n; i++) {
        free(list[i]);
    }
    free(list);
}

static void free_entries(BrowserState *st) {
    free(st->entries);
    st->entries = NULL;
    st->entry_count = 0;
    free(st->selected);
    st->selected = NULL;
    free(st->git_entries);
    st->git_entries = NULL;
    st->git_entry_count = 0;
}

static void load_entries(BrowserState *st) {
    free_entries(st);
    st->preview.path[0] = '\0';

    if (st->search_query[0] != '\0') {
        BrowserEntry *found = NULL;
        size_t found_count = 0;
        size_t found_cap = 0;
        scan_recursive(st, st->cwd, 0, &found, &found_count, &found_cap);
        st->entries = found;
        st->entry_count = found_count;
        st->selected = calloc(found_count > 0 ? found_count : 1, sizeof(int));
        st->select_count = 0;
        st->sel_index = 0;
        return;
    }

    DIR *dp = opendir(st->cwd);
    if (!dp) {
        return;
    }

    BrowserEntry *entries = NULL;
    size_t count = 0;
    size_t capacity = 0;

    struct dirent *entry;
    while ((entry = readdir(dp)) != NULL) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) {
            continue;
        }
        int hidden = entry->d_name[0] == '.';
        if (hidden && !st->show_hidden) {
            continue;
        }
        char full[4096];
        snprintf(full, sizeof(full), "%s/%s", st->cwd, entry->d_name);
        struct stat s;
        int is_dir = 0;
        long long size = 0;
        long long mtime = 0;
        if (lstat(full, &s) == 0) {
            is_dir = S_ISDIR(s.st_mode);
            size = s.st_size;
            mtime = (long long)s.st_mtime * 1000;
        }

        if (st->mode == BROWSE_MODE_DIR && !is_dir) {
            continue;
        }

        if (count == capacity) {
            capacity = capacity ? capacity * 2 : 64;
            entries = realloc(entries, capacity * sizeof(BrowserEntry));
        }
        snprintf(entries[count].name, sizeof(entries[count].name), "%s", entry->d_name);
        entries[count].is_dir = is_dir;
        entries[count].hidden = hidden;
        entries[count].size = size;
        entries[count].mtime_ms = mtime;
        count++;
    }
    closedir(dp);

    SortableEntry *sortables = malloc((count > 0 ? count : 1) * sizeof(SortableEntry));
    for (size_t i = 0; i < count; i++) {
        snprintf(sortables[i].name, sizeof(sortables[i].name), "%s", entries[i].name);
        sortables[i].is_dir = entries[i].is_dir;
        sortables[i].hidden = entries[i].hidden;
        sortables[i].size = entries[i].size;
        sortables[i].mtime_ms = entries[i].mtime_ms;
    }
    sort_ls_entries(sortables, count, st->sort);

    BrowserEntry *sorted = malloc((count > 0 ? count : 1) * sizeof(BrowserEntry));
    for (size_t i = 0; i < count; i++) {
        for (size_t j = 0; j < count; j++) {
            if (strcmp(entries[j].name, sortables[i].name) == 0) {
                sorted[i] = entries[j];
                break;
            }
        }
    }
    free(entries);
    free(sortables);

    st->entries = sorted;
    st->entry_count = count;
    st->selected = calloc(count > 0 ? count : 1, sizeof(int));
    st->select_count = 0;
    if (st->sel_index >= count && count > 0) {
        st->sel_index = count - 1;
    }
    if (count == 0) {
        st->sel_index = 0;
    }

    st->git_entries = git_file_statuses(st->cwd, &st->git_entry_count);
}

static const GitFileEntry *git_lookup(BrowserState *st, const char *name) {
    for (size_t i = 0; i < st->git_entry_count; i++) {
        if (strcmp(st->git_entries[i].name, name) == 0) {
            return &st->git_entries[i];
        }
    }
    return NULL;
}

static void compute_grid(BrowserState *st, int list_w) {
    size_t max_name = 4;
    for (size_t i = 0; i < st->entry_count; i++) {
        size_t l = strlen(st->entries[i].name) + (st->entries[i].is_dir ? 1 : 0);
        if (l > max_name) {
            max_name = l;
        }
    }
    int col_w = (int)max_name + 4;
    int cols = list_w / col_w;
    if (cols < 1) {
        cols = 1;
    }
    if (st->entry_count > 0 && (size_t)cols > st->entry_count) {
        cols = (int)st->entry_count;
    }
    st->num_cols = cols;
    st->num_rows = cols > 0 ? (int)((st->entry_count + (size_t)cols - 1) / (size_t)cols) : 0;
}

static void full_path_of(BrowserState *st, size_t idx, char *out, size_t out_size) {
    snprintf(out, out_size, "%s/%s", st->cwd, st->entries[idx].name);
}

static const char *git_badge_for(BrowserState *st, const BrowserEntry *e) {
    const GitFileEntry *g = git_lookup(st, e->name);
    return g ? git_status_badge(g->status) : NULL;
}

static pid_t g_feh_pid = 0;

static void kill_feh(void) {
    if (g_feh_pid > 0) {
        kill(g_feh_pid, SIGTERM);
        waitpid(g_feh_pid, NULL, WNOHANG);
        g_feh_pid = 0;
    }
}

static int has_feh(void) {
    const char *path_env = getenv("PATH");
    if (!path_env) {
        path_env = "/usr/bin:/bin";
    }
    char pbuf[4096];
    snprintf(pbuf, sizeof(pbuf), "%s", path_env);
    char *tok = strtok(pbuf, ":");
    while (tok) {
        char full[4096];
        snprintf(full, sizeof(full), "%s/feh", tok);
        if (access(full, X_OK) == 0) {
            return 1;
        }
        tok = strtok(NULL, ":");
    }
    return 0;
}

static void open_image_with_feh(const char *full_path) {
    kill_feh();
    if (!has_feh()) {
        return;
    }
    pid_t pid = fork();
    if (pid == 0) {
        int null_fd = open("/dev/null", O_RDWR);
        if (null_fd >= 0) {
            dup2(null_fd, STDIN_FILENO);
            dup2(null_fd, STDOUT_FILENO);
            dup2(null_fd, STDERR_FILENO);
            close(null_fd);
        }
        setsid();
        execlp("feh", "feh", "--borderless", "--hide-pointer", "--scale-down",
               "--no-menus", "--auto-zoom", full_path, (char *)NULL);
        _exit(127);
    }
    if (pid > 0) {
        g_feh_pid = pid;
    }
}

static void draw(BrowserState *st) {
    tui_begin_frame();

    const MoveMode *mm = file_ops_get_move_mode();
    NavRows nr;
    navrows_init(&nr);
    int nav_rows = 2;

    if (st->preview.is_browse_mode) {
        nav_rows = 1;
        size_t r0 = navrows_add_row(&nr);
        const char *ent_label = "Enter/Open";
        if (st->preview.content && st->preview.content->kind == PREVIEW_DIR &&
            st->preview.browse_idx >= 0 && (size_t)st->preview.browse_idx < st->preview.content->entry_count) {
            ent_label = st->preview.content->entries[st->preview.browse_idx].is_dir ? "Enter" : "Open";
        }
        navrows_add_item(&nr, r0, "Nav", "Navigate", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Spc", "Select Dir", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Ent", ent_label, NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Tab", "Parent", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Esc", "Back", NAV_DEFAULT);
    } else if (st->preview.is_preview_mode) {
        nav_rows = 1;
        size_t r0 = navrows_add_row(&nr);
        navrows_add_item(&nr, r0, "Nav", "Navigate text", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Esc", "Back to files", NAV_DEFAULT);
    } else if (mm && mm->active) {
        nav_rows = 1;
        size_t r0 = navrows_add_row(&nr);
        navrows_add_item(&nr, r0, "Nav", "Navigate", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Ent", "Enter Dir", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Tab", "Parent", NAV_DEFAULT);
        navrows_add_item(&nr, r0, ".", "Hidden", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Y", "Move Here", NAV_GREEN);
        navrows_add_item(&nr, r0, "Esc", "Cancel", NAV_RED);
    } else {
        int cursor_is_dir = (st->entry_count > 0 && st->sel_index < st->entry_count && st->entries[st->sel_index].is_dir);
        const char *ent_label = cursor_is_dir ? "Enter" : "Open";
        const char *o_label = cursor_is_dir ? "Browse" : "Preview";
        size_t r0 = navrows_add_row(&nr);
        navrows_add_item(&nr, r0, "Nav", "Navigate", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Spc", "Select", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "A", "All", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Ent", ent_label, NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Tab", "Parent", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "O", o_label, NAV_DEFAULT);
        navrows_add_item(&nr, r0, "P", st->preview_pref == PREVIEW_PREF_SPLIT ? "Overlay" : "Split", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Esc", "Quit", NAV_DEFAULT);
        size_t r1 = navrows_add_row(&nr);
        navrows_add_item(&nr, r1, "C", "Copy", NAV_DEFAULT);
        navrows_add_item(&nr, r1, "X", "Cut", NAV_YELLOW);
        navrows_add_item(&nr, r1, "V", "Paste", NAV_DEFAULT);
        navrows_add_item(&nr, r1, "R", "Rename", NAV_DEFAULT);
        navrows_add_item(&nr, r1, "M", "Move", NAV_DEFAULT);
        navrows_add_item(&nr, r1, "D", "Delete", NAV_RED);
        navrows_add_item(&nr, r1, "H", "History", NAV_DEFAULT);
        navrows_add_item(&nr, r1, ".", st->show_hidden ? "Hide Hidden" : "Show Hidden", NAV_DEFAULT);
    }
    tui_draw_navbar(&nr);
    navrows_free(&nr);
    PreviewMode pmode = preview_get_mode(st->preview_pref);
    int cols_total = tui_cols();
    int list_w = st->preview_visible && pmode == PREVIEW_MODE_SPLIT ? preview_list_cols() : cols_total;

    if (st->preview_visible && !st->preview.is_browse_mode) {
        if (st->entry_count > 0 && st->sel_index < st->entry_count) {
            char full[4096];
            full_path_of(st, st->sel_index, full, sizeof(full));
            preview_update(&st->preview, full);
        } else {
            st->preview.path[0] = '\0';
            preview_free_content(st->preview.content);
            st->preview.content = NULL;
        }
    }

    compute_grid(st, list_w);

    int start_r = nav_rows + 2;
    int end_r = tui_rows() - 1;
    if (st->preview_visible && pmode == PREVIEW_MODE_OVERLAY) {
        end_r = tui_rows() - OVERLAY_LINES - 2;
        if (end_r < start_r) {
            end_r = start_r;
        }
    }
    int vis_rows_count = end_r - start_r + 1;
    if (vis_rows_count < 1) {
        vis_rows_count = 1;
    }

    int col_w = st->num_cols > 0 ? list_w / st->num_cols : list_w;

    int sel_row = (st->num_cols > 0 && st->num_rows > 0) ? (int)(st->sel_index) % st->num_rows : 0;

    int row_scroll = 0;
    if (sel_row >= vis_rows_count) {
        row_scroll = sel_row - vis_rows_count + 1;
    }

    int is_split = (st->preview_visible && pmode == PREVIEW_MODE_SPLIT);

    if (st->entry_count == 0) {
        if (is_split) {
            if (st->search_query[0] != '\0') {
                char msg[256];
                snprintf(msg, sizeof(msg), "  no results for \"%s\"", st->search_query);
                char *padded = tui_pad_or_trim(msg, list_w);
                printf("\x1b[%d;1H\x1b[2m%s\x1b[0m", start_r, padded);
                free(padded);
            } else {
                char *padded = tui_pad_or_trim("  (empty)", list_w);
                printf("\x1b[%d;1H\x1b[2m%s\x1b[0m", start_r, padded);
                free(padded);
            }
            char *empty_line = tui_pad_or_trim("", list_w);
            for (int i = 1; i < vis_rows_count; i++) {
                printf("\x1b[%d;1H%s", start_r + i, empty_line);
            }
            free(empty_line);
        } else {
            if (st->search_query[0] != '\0') {
                printf("\x1b[%d;1H\x1b[2K\x1b[2m  no results for \"\x1b[0m%s\x1b[2m\"\x1b[0m", start_r,
                       st->search_query);
            } else {
                printf("\x1b[%d;1H\x1b[2K\x1b[2m  (empty)\x1b[0m", start_r);
            }
            for (int i = 1; i < vis_rows_count; i++) {
                printf("\x1b[%d;1H\x1b[2K", start_r + i);
            }
        }
    } else {
        char *empty_line = is_split ? tui_pad_or_trim("", list_w) : NULL;
        for (int r = 0; r < vis_rows_count; r++) {
            if (is_split) {
                printf("\x1b[%d;1H", start_r + r);
            } else {
                printf("\x1b[%d;1H\x1b[2K", start_r + r);
            }
            int actual_row = r + row_scroll;
            if (actual_row >= st->num_rows) {
                if (is_split && empty_line) {
                    fputs(empty_line, stdout);
                }
                continue;
            }
            StrBuf line;
            strbuf_init(&line);
            for (int c = 0; c < st->num_cols; c++) {
                size_t idx = (size_t)(c * st->num_rows + actual_row);
                if (idx >= st->entry_count) {
                    for (int k = 0; k < col_w; k++) {
                        strbuf_push_char(&line, ' ');
                    }
                    continue;
                }
                const BrowserEntry *e = &st->entries[idx];
                int is_sel = (idx == st->sel_index);
                int is_marked = st->selected[idx];

                char cell[1200];
                const char *badge = git_badge_for(st, e);
                snprintf(cell, sizeof(cell), "%s%s%s%s%s", is_marked ? "\xe2\x9c\x93 " : "  ", e->name,
                         e->is_dir ? "/" : "", badge ? " " : "", badge ? badge : "");

                char *padded = tui_pad_or_trim(cell, col_w - 1);
                if (is_sel) {
                    strbuf_push_str(&line, "\x1b[47;30;1m");
                    strbuf_push_str(&line, padded);
                    strbuf_push_str(&line, "\x1b[0m ");
                } else if (e->is_dir) {
                    strbuf_push_str(&line, "\x1b[38;2;107;191;255;1m");
                    strbuf_push_str(&line, padded);
                    strbuf_push_str(&line, "\x1b[0m ");
                } else if (e->hidden) {
                    strbuf_push_str(&line, "\x1b[2m");
                    strbuf_push_str(&line, padded);
                    strbuf_push_str(&line, "\x1b[0m ");
                } else {
                    strbuf_push_str(&line, padded);
                    strbuf_push_char(&line, ' ');
                }
                free(padded);
            }
            if (is_split) {
                int cur_len = (int)st->num_cols * col_w;
                while (cur_len < list_w) {
                    strbuf_push_char(&line, ' ');
                    cur_len++;
                }
            }
            fputs(line.data, stdout);
            strbuf_free(&line);
        }
        if (empty_line) {
            free(empty_line);
        }
    }

    if (st->preview_visible) {
        if (pmode == PREVIEW_MODE_SPLIT) {
            preview_draw_split(&st->preview, nav_rows, list_w);
        } else {
            preview_draw_overlay(&st->preview, nav_rows);
        }
    }

    char left[512];
    const char *msg = (now_millis() < st->status_until) ? st->status_msg : NULL;
    char cwd_disp[4096];
    const char *home = getenv("HOME");
    if (home && strncmp(st->cwd, home, strlen(home)) == 0) {
        snprintf(cwd_disp, sizeof(cwd_disp), "~%s", st->cwd + strlen(home));
    } else {
        snprintf(cwd_disp, sizeof(cwd_disp), "%s", st->cwd);
    }
    if (msg) {
        snprintf(left, sizeof(left), "%s  \xe2\x80\x94  %s", cwd_disp, msg);
    } else if (st->search_query[0] != '\0') {
        snprintf(left, sizeof(left), "%s  /%s  (%zu result%s)", cwd_disp, st->search_query, st->entry_count,
                 st->entry_count == 1 ? "" : "s");
    } else {
        snprintf(left, sizeof(left), "%s  %zu item%s%s", cwd_disp, st->entry_count,
                 st->entry_count == 1 ? "" : "s", st->show_hidden ? "  [hidden shown]" : "");
    }
    if (mm && mm->active) {
        int rows = tui_rows();
        char move_bar[512];
        snprintf(move_bar, sizeof(move_bar),
                 "  \x1b[38;5;216;1mMove \x1b[0;37m%s  \x1b[42;30;1m Y \x1b[0m Move Here  \x1b[41;37;1m Esc \x1b[0m Cancel",
                 mm->label);
        printf("\x1b[%d;1H\x1b[2K", rows - 1);
        printf("\x1b[%d;1H\x1b[2K%s", rows, move_bar);
    } else {
        char right[128] = "";
        const char *mode_str = st->preview.is_browse_mode ? " \x1b[36m[browse]\x1b[0m"
            : (st->preview.is_preview_mode ? " \x1b[36m[preview]\x1b[0m"
            : (pmode == PREVIEW_MODE_SPLIT ? " \x1b[2m[split]\x1b[0m" : " \x1b[2m[overlay]\x1b[0m"));
        const char *pg_hint = st->preview.content ? "  \x1b[1;37m[\x1b[36;1mPgUp/PgDn\x1b[0;1;37m]\x1b[2m Scroll\x1b[0m" : "";

        int more = (int)st->num_rows - (row_scroll + vis_rows_count);
        if ((int)st->num_rows > vis_rows_count) {
            if (more > 0) {
                snprintf(right, sizeof(right), "%s%s  \x1b[2m\xe2\x86\x93 %d more\x1b[0m", pg_hint, mode_str, more);
            } else {
                snprintf(right, sizeof(right), "%s%s  \x1b[2mend\x1b[0m", pg_hint, mode_str);
            }
        } else {
            snprintf(right, sizeof(right), "%s%s", pg_hint, mode_str);
        }
        tui_draw_bottom_bar(left, right);
    }

    tui_end_frame();
}

static BrowserState *g_active_browser_st = NULL;
typedef void (*PopupRedrawFn)(void);
static PopupRedrawFn g_popup_redraw = NULL;

static void on_search_render_bg(void) {
    if (g_active_browser_st) {
        draw(g_active_browser_st);
    }
}

static void on_search_change(const char *value) {
    BrowserState *st = g_active_browser_st;
    if (!st) {
        return;
    }
    snprintf(st->search_query, sizeof(st->search_query), "%s", value);
    st->search_active = 1;
    st->sel_index = 0;
    load_entries(st);
}

static void on_browser_resize(void) {
    if (g_active_browser_st) {
        tui_clear_screen();
        draw(g_active_browser_st);
        if (g_popup_redraw) {
            g_popup_redraw();
        }
    }
}

static int read_raw_byte(void) {
    return tui_read_byte();
}

static void move_selection(BrowserState *st, int d_row, int d_col) {
    if (st->entry_count == 0 || st->num_rows == 0 || st->num_cols == 0) {
        return;
    }
    int row = (int)(st->sel_index) % st->num_rows;
    int col = (int)(st->sel_index) / st->num_rows;

    row += d_row;
    col += d_col;

    if (row < 0) {
        row = st->num_rows - 1;
    }
    if (row >= st->num_rows) {
        row = 0;
    }
    if (col < 0) {
        col = st->num_cols - 1;
    }
    if (col >= st->num_cols) {
        col = 0;
    }

    size_t idx = (size_t)(col * st->num_rows + row);
    if (idx >= st->entry_count) {
        idx = st->entry_count - 1;
    }
    st->sel_index = idx;
}

static void toggle_select_current(BrowserState *st) {
    if (st->entry_count == 0) {
        return;
    }
    if (st->selected[st->sel_index]) {
        st->selected[st->sel_index] = 0;
        st->select_count--;
    } else {
        st->selected[st->sel_index] = 1;
        st->select_count++;
    }
}

static size_t collect_selected(BrowserState *st, size_t **out_indices) {
    size_t count = 0;
    for (size_t i = 0; i < st->entry_count; i++) {
        if (st->selected[i]) {
            count++;
        }
    }
    if (count == 0 && st->entry_count > 0) {
        *out_indices = malloc(sizeof(size_t));
        (*out_indices)[0] = st->sel_index;
        return 1;
    }
    *out_indices = malloc((count > 0 ? count : 1) * sizeof(size_t));
    size_t j = 0;
    for (size_t i = 0; i < st->entry_count; i++) {
        if (st->selected[i]) {
            (*out_indices)[j++] = i;
        }
    }
    return count;
}

static void clear_selection(BrowserState *st) {
    for (size_t i = 0; i < st->entry_count; i++) {
        st->selected[i] = 0;
    }
    st->select_count = 0;
}

static int is_video_ext(const char *name) {
    const char *dot = strrchr(name, '.');
    if (!dot) {
        return 0;
    }
    static const char *exts[] = {"mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v"};
    for (size_t i = 0; i < sizeof(exts) / sizeof(exts[0]); i++) {
        if (strcasecmp(dot + 1, exts[i]) == 0) {
            return 1;
        }
    }
    return 0;
}

static int is_image_ext_name(const char *name) {
    const char *dot = strrchr(name, '.');
    if (!dot) {
        return 0;
    }
    static const char *exts[] = {"png", "jpg", "jpeg", "gif", "bmp", "webp", "ico"};
    for (size_t i = 0; i < sizeof(exts) / sizeof(exts[0]); i++) {
        if (strcasecmp(dot + 1, exts[i]) == 0) {
            return 1;
        }
    }
    return 0;
}

static const char *const EDITOR_CANDIDATES[] = {
    "nvim", "vim", "vi", "nano", "emacs", "micro", "hx", "helix", "code", "gedit"
};
#define EDITOR_CANDIDATES_COUNT (sizeof(EDITOR_CANDIDATES) / sizeof(EDITOR_CANDIDATES[0]))

static size_t get_installed_editors(const char *installed[], size_t max_count) {
    size_t count = 0;
    const char *path_env = getenv("PATH");
    if (!path_env) {
        return 0;
    }
    for (size_t i = 0; i < EDITOR_CANDIDATES_COUNT && count < max_count; i++) {
        char *copy = strdup(path_env);
        if (!copy) continue;
        char *saveptr = NULL;
        char *dir = strtok_r(copy, ":", &saveptr);
        int found = 0;
        while (dir) {
            char full[4096];
            snprintf(full, sizeof(full), "%s/%s", dir, EDITOR_CANDIDATES[i]);
            if (access(full, X_OK) == 0) {
                found = 1;
                break;
            }
            dir = strtok_r(NULL, ":", &saveptr);
        }
        free(copy);
        if (found) {
            installed[count++] = EDITOR_CANDIDATES[i];
        }
    }
    return count;
}

static void launch_editor(const char *editor, const char *full_path) {
    Command cmd;
    memset(&cmd, 0, sizeof(cmd));
    cmd.cmd = (char *)editor;
    char *args[1];
    args[0] = (char *)full_path;
    cmd.args = args;
    cmd.argc = 1;

    tui_exit_alt();
    int exit_code = 0;
    platform_spawn_pty(&cmd, &exit_code);
    tui_enter_alt();
}

typedef struct {
    BrowserState *st;
    const char **installed;
    size_t count;
    size_t e_sel;
    const char *full_path;
} EditorPickerContext;

static EditorPickerContext *g_active_picker_ctx = NULL;

static void draw_editor_picker_popup(void) {
    if (!g_active_picker_ctx) return;
    EditorPickerContext *ctx = g_active_picker_ctx;
    int cols = tui_cols();
    int rows = tui_rows();

    int ew = 0;
    for (size_t i = 0; i < ctx->count; i++) {
        int l = (int)strlen(ctx->installed[i]);
        if (l > ew) ew = l;
    }
    ew += 4;

    int popup_w = (int)ctx->count * (ew + 1);
    if (popup_w < 50) popup_w = 50;
    if (popup_w > cols - 10) popup_w = cols - 10;
    if (popup_w > cols - 2) popup_w = cols - 2;
    int popup_h = 7;
    int start_y = (rows - popup_h) / 2;
    int start_x = (cols - popup_w) / 2;
    if (start_y < 1) start_y = 1;
    if (start_x < 1) start_x = 1;

    /* Top border */
    printf("\x1b[%d;%dH\x1b[38;5;244m\xe2\x94\x8f", start_y, start_x);
    for (int i = 0; i < popup_w - 2; i++) printf("\xe2\x94\x81");
    printf("\xe2\x94\x93\x1b[0m");

    /* Body */
    for (int r = 1; r < popup_h - 1; r++) {
        printf("\x1b[%d;%dH\x1b[38;5;244m\xe2\x94\x83\x1b[0m", start_y + r, start_x);
        for (int i = 0; i < popup_w - 2; i++) putchar(' ');
        printf("\x1b[38;5;244m\xe2\x94\x83\x1b[0m");
    }

    /* Bottom border */
    printf("\x1b[%d;%dH\x1b[38;5;244m\xe2\x94\x97", start_y + popup_h - 1, start_x);
    for (int i = 0; i < popup_w - 2; i++) printf("\xe2\x94\x81");
    printf("\xe2\x94\x9b\x1b[0m");

    /* Header */
    const char *header = " CHOOSE EDITOR ";
    int hlen = (int)strlen(header);
    int hx = start_x + (popup_w - hlen) / 2;
    printf("\x1b[%d;%dH\x1b[1;37m%s\x1b[0m", start_y + 1, hx, header);

    /* Divider */
    printf("\x1b[%d;%dH\x1b[2m", start_y + 2, start_x + 2);
    for (int i = 0; i < popup_w - 4; i++) printf("\xe2\x94\x80");
    printf("\x1b[0m");

    /* Editor list */
    StrBuf eline;
    strbuf_init(&eline);
    for (size_t i = 0; i < ctx->count; i++) {
        if (i == ctx->e_sel) {
            strbuf_push_str(&eline, "\x1b[47;30;1m  ");
            strbuf_push_str(&eline, ctx->installed[i]);
            strbuf_push_str(&eline, "  \x1b[0m ");
        } else {
            strbuf_push_str(&eline, "\x1b[36m  ");
            strbuf_push_str(&eline, ctx->installed[i]);
            strbuf_push_str(&eline, "  \x1b[0m ");
        }
    }
    int elen = (int)tui_visible_len(eline.data);
    int ex = start_x + (popup_w - elen) / 2;
    if (ex < start_x + 1) ex = start_x + 1;
    printf("\x1b[%d;%dH%s", start_y + 3, ex, eline.data);
    strbuf_free(&eline);

    /* File label */
    const char *base_name = strrchr(ctx->full_path, '/');
    base_name = base_name ? base_name + 1 : ctx->full_path;
    char flabel[512];
    snprintf(flabel, sizeof(flabel), "File: %s", base_name);
    int flen = (int)strlen(flabel);
    if (flen > popup_w - 4) {
        flen = popup_w - 4;
        flabel[flen] = '\0';
    }
    int fx = start_x + (popup_w - flen) / 2;
    printf("\x1b[%d;%dH\x1b[2m%s\x1b[0m", start_y + 5, fx, flabel);
    fflush(stdout);
}

static int show_editor_picker(BrowserState *st, const char *full_path) {
    const char *installed[EDITOR_CANDIDATES_COUNT];
    size_t count = get_installed_editors(installed, EDITOR_CANDIDATES_COUNT);

    if (count == 0) {
        set_status(st, "no editors found");
        return 0;
    }

    if (count == 1) {
        launch_editor(installed[0], full_path);
        return 1;
    }

    EditorPickerContext ctx;
    ctx.st = st;
    ctx.installed = installed;
    ctx.count = count;
    ctx.e_sel = 0;
    ctx.full_path = full_path;

    g_active_picker_ctx = &ctx;
    g_popup_redraw = draw_editor_picker_popup;

    int ret = 0;
    for (;;) {
        draw(st);
        draw_editor_picker_popup();

        int c = read_raw_byte();
        if (c < 0) continue;
        if (c == 3) {
            ret = -1;
            break;
        }
        if (c == 0x1b) {
            int next = tui_read_byte_after_esc();
            if (next == -1) {
                ret = 0;
                break;
            }
            if (next == '[') {
                int c3 = read_raw_byte();
                if (c3 == 'D') {
                    if (ctx.e_sel > 0) ctx.e_sel--;
                    continue;
                }
                if (c3 == 'C') {
                    if (ctx.e_sel + 1 < count) ctx.e_sel++;
                    continue;
                }
            }
            continue;
        }
        if (c == 'h' || c == 'H') {
            if (ctx.e_sel > 0) ctx.e_sel--;
            continue;
        }
        if (c == 'l' || c == 'L') {
            if (ctx.e_sel + 1 < count) ctx.e_sel++;
            continue;
        }
        if (c == 'q' || c == 'Q') {
            ret = 0;
            break;
        }
        if (c == '\r' || c == '\n') {
            launch_editor(installed[ctx.e_sel], full_path);
            ret = 1;
            break;
        }
    }

    g_active_picker_ctx = NULL;
    g_popup_redraw = NULL;
    return ret;
}

static void draw_video_popup(void) {
    int cols = tui_cols();
    int rows = tui_rows();
    const char *msg = "Opening video files is not yet supported.";
    const char *header = " Video Not Supported ";
    const char *ok_label = "  Press any key to dismiss  ";
    int msg_len = (int)strlen(msg);

    int popup_w = msg_len + 6;
    if (popup_w < 48) popup_w = 48;
    if (popup_w > cols - 8) popup_w = cols - 8;
    if (popup_w > cols - 2) popup_w = cols - 2;
    int popup_h = 7;
    int start_y = (rows - popup_h) / 2;
    int start_x = (cols - popup_w) / 2;
    if (start_y < 1) start_y = 1;
    if (start_x < 1) start_x = 1;

    /* Top border */
    printf("\x1b[%d;%dH\x1b[38;5;244m\xe2\x94\x8f", start_y, start_x);
    for (int i = 0; i < popup_w - 2; i++) printf("\xe2\x94\x81");
    printf("\xe2\x94\x93\x1b[0m");

    /* Body */
    for (int r = 1; r < popup_h - 1; r++) {
        printf("\x1b[%d;%dH\x1b[38;5;244m\xe2\x94\x83\x1b[0m", start_y + r, start_x);
        for (int i = 0; i < popup_w - 2; i++) putchar(' ');
        printf("\x1b[38;5;244m\xe2\x94\x83\x1b[0m");
    }

    /* Bottom border */
    printf("\x1b[%d;%dH\x1b[38;5;244m\xe2\x94\x97", start_y + popup_h - 1, start_x);
    for (int i = 0; i < popup_w - 2; i++) printf("\xe2\x94\x81");
    printf("\xe2\x94\x9b\x1b[0m");

    /* Header */
    int hlen = (int)strlen(header);
    int hx = start_x + (popup_w - hlen) / 2;
    printf("\x1b[%d;%dH\x1b[1;33m%s\x1b[0m", start_y + 1, hx, header);

    /* Divider */
    printf("\x1b[%d;%dH\x1b[2m", start_y + 2, start_x + 2);
    for (int i = 0; i < popup_w - 4; i++) printf("\xe2\x94\x80");
    printf("\x1b[0m");

    /* Message */
    int mx = start_x + (popup_w - msg_len) / 2;
    printf("\x1b[%d;%dH\x1b[37m%s\x1b[0m", start_y + 3, mx, msg);

    /* Dismiss prompt */
    int ok_len = (int)strlen(ok_label);
    int ok_x = start_x + (popup_w - ok_len) / 2;
    printf("\x1b[%d;%dH\x1b[2m%s\x1b[0m", start_y + 5, ok_x, ok_label);
    fflush(stdout);
}

static void show_video_not_supported_popup(BrowserState *st) {
    g_popup_redraw = draw_video_popup;

    for (;;) {
        draw(st);
        draw_video_popup();

        int c = read_raw_byte();
        if (c < 0) continue;
        if (c == 0x1b) {
            (void)tui_read_byte_after_esc();
        }
        break;
    }

    g_popup_redraw = NULL;
}

static int browser_preview_vis_h(const BrowserState *st) {
    PreviewMode pmode = preview_get_mode(st->preview_pref);
    int is_split = (st->preview_visible && pmode == PREVIEW_MODE_SPLIT);
    int vis_h = is_split ? (tui_rows() - 4) : OVERLAY_LINES;
    return vis_h < 1 ? 1 : vis_h;
}

static void browser_exit_browse(BrowserState *st) {
    kill_feh();
    st->preview.is_browse_mode = 0;
    st->preview.browse_idx = 0;
    st->browse_stack_len = 0;
    st->preview.scroll_top = 0;
}

static void browser_enter_browse(BrowserState *st) {
    if (!st->preview.content || st->preview.content->kind != PREVIEW_DIR) return;
    st->preview.is_browse_mode = 1;
    st->preview.browse_idx = 0;
    st->browse_stack_len = 0;
    snprintf(st->browse_stack[0].path, sizeof(st->browse_stack[0].path), "%s", st->preview.path);
    st->browse_stack[0].idx = 0;
    st->browse_stack[0].scroll_top = st->preview.scroll_top;
    st->browse_stack_len = 1;
    int vis_h = browser_preview_vis_h(st);
    preview_browse_move(&st->preview, 0, vis_h);
}

static void browser_browse_parent(BrowserState *st) {
    if (st->browse_stack_len <= 1) {
        browser_exit_browse(st);
        return;
    }
    st->browse_stack_len--;
    const BrowseStackFrame *parent = &st->browse_stack[st->browse_stack_len - 1];
    preview_force_update(&st->preview, parent->path);
    st->preview.browse_idx = parent->idx;
    st->preview.scroll_top = parent->scroll_top;
    int vis_h = browser_preview_vis_h(st);
    preview_browse_move(&st->preview, 0, vis_h);
}

static void browser_browse_enter(BrowserState *st, BrowserResult *result) {
    if (!st->preview.content || st->preview.content->kind != PREVIEW_DIR) return;
    size_t count = st->preview.content->entry_count;
    if (count == 0 || st->preview.browse_idx >= (int)count) return;

    const PreviewDirEntry *entry = &st->preview.content->entries[st->preview.browse_idx];
    char resolved[4096];
    if (strcmp(st->preview.path, "/") == 0) {
        snprintf(resolved, sizeof(resolved), "/%s", entry->name);
    } else {
        snprintf(resolved, sizeof(resolved), "%s/%s", st->preview.path, entry->name);
    }

    if (entry->is_dir) {
        if (st->browse_stack_len > 0 && st->browse_stack_len < 32) {
            st->browse_stack[st->browse_stack_len - 1].idx = st->preview.browse_idx;
            st->browse_stack[st->browse_stack_len - 1].scroll_top = st->preview.scroll_top;
            snprintf(st->browse_stack[st->browse_stack_len].path,
                     sizeof(st->browse_stack[st->browse_stack_len].path), "%s", resolved);
            st->browse_stack[st->browse_stack_len].idx = 0;
            st->browse_stack[st->browse_stack_len].scroll_top = 0;
            st->browse_stack_len++;
        }
        preview_force_update(&st->preview, resolved);
        st->preview.browse_idx = 0;
        int vis_h = browser_preview_vis_h(st);
        preview_browse_move(&st->preview, 0, vis_h);
    } else if (is_image_ext_name(entry->name)) {
        if (has_feh()) {
            open_image_with_feh(resolved);
        } else {
            set_status(st, "feh not installed: sudo apt install feh");
        }
    } else if (is_video_ext(entry->name)) {
        show_video_not_supported_popup(st);
    } else {
        int ret = show_editor_picker(st, resolved);
        if (ret < 0) {
            kill_feh();
            tui_set_resize_callback(NULL);
            g_active_browser_st = NULL;
            g_popup_redraw = NULL;
            free_entries(st);
            preview_free_content(st->preview.content);
            st->preview.content = NULL;
            tui_exit_alt();
            platform_raw_mode_disable();
            result->kind = BROWSER_RESULT_QUIT;
            return;
        }
        if (ret > 0) {
            browser_exit_browse(st);
            char parent[4096];
            snprintf(parent, sizeof(parent), "%s", resolved);
            char *slash = strrchr(parent, '/');
            if (slash && slash != parent) {
                *slash = '\0';
            } else if (slash == parent) {
                parent[1] = '\0';
            }
            snprintf(st->cwd, sizeof(st->cwd), "%s", parent);
            st->search_query[0] = '\0';
            st->search_active = 0;
            st->sel_index = 0;
            load_entries(st);
        }
    }
}

BrowserResult interactive_browser_run(BrowseMode mode) {
    BrowserState st;
    memset(&st, 0, sizeof(st));
    st.mode = mode;
    st.sort = DEFAULT_LS_SORT;
    st.preview_pref = PREVIEW_PREF_AUTO;
    st.preview_visible = 1;
    preview_state_init(&st.preview);
    bookmarks_load();

    if (!getcwd(st.cwd, sizeof(st.cwd))) {
        snprintf(st.cwd, sizeof(st.cwd), "/");
    }
    char start_cwd[4096];
    snprintf(start_cwd, sizeof(start_cwd), "%s", st.cwd);

    load_entries(&st);

    platform_raw_mode_enable();
    tui_enter_alt();
    tui_clear_screen();
    g_active_browser_st = &st;
    tui_set_resize_callback(on_browser_resize);

    BrowserResult result;
    memset(&result, 0, sizeof(result));
    result.kind = BROWSER_RESULT_QUIT;

    for (;;) {
        draw(&st);

        int c = read_raw_byte();
        if (c < 0) {
            continue;
        }

        /* T-015: Ctrl+B opens Bookmark Picker */
        if (c == 2) {
            BookmarkPickerResult bres = bookmark_picker_show();
            tui_clear_screen();
            if (bres.selected && bres.path[0] != '\0') {
                snprintf(st.cwd, sizeof(st.cwd), "%s", bres.path);
                st.search_query[0] = '\0';
                st.sel_index = 0;
                load_entries(&st);
            }
            continue;
        }

        /* Browse mode in preview panel */
        if (st.preview.is_browse_mode) {
            if (c == 3) {
                browser_exit_browse(&st);
                kill_feh();
                tui_set_resize_callback(NULL);
                g_active_browser_st = NULL;
                g_popup_redraw = NULL;
                free_entries(&st);
                preview_free_content(st.preview.content);
                st.preview.content = NULL;
                tui_exit_alt();
                platform_raw_mode_disable();
                result.kind = BROWSER_RESULT_QUIT;
                return result;
            }
            if (c == 'q') {
                browser_exit_browse(&st);
                continue;
            }
            if (c == 0x1b) {
                int next = tui_read_byte_after_esc();
                if (next != '[') {
                    browser_exit_browse(&st);
                    continue;
                }
                int c3 = read_raw_byte();
                int vis_h = browser_preview_vis_h(&st);
                if (c3 == 'A') preview_browse_move(&st.preview, -1, vis_h);
                else if (c3 == 'B') preview_browse_move(&st.preview, 1, vis_h);
                else if (c3 == '5' || c3 == '6') {
                    int c4 = read_raw_byte();
                    if (c4 == '~') {
                        if (c3 == '5') preview_browse_move(&st.preview, -5, vis_h);
                        else preview_browse_move(&st.preview, 5, vis_h);
                    }
                }
                continue;
            }
            if (c == '\t') {
                browser_browse_parent(&st);
                continue;
            }
            if (c == '\r' || c == '\n') {
                browser_browse_enter(&st, &result);
                if (result.kind == BROWSER_RESULT_QUIT) return result;
                continue;
            }
            if (c == ' ') {
                char target[4096];
                snprintf(target, sizeof(target), "%s", st.preview.path);
                browser_exit_browse(&st);
                snprintf(st.cwd, sizeof(st.cwd), "%s", target);
                st.search_query[0] = '\0';
                st.search_active = 0;
                st.sel_index = 0;
                load_entries(&st);
                continue;
            }
            continue;
        }

        /* T-017: Focus in preview mode */
        if (st.preview.is_preview_mode) {
            if (c == 3 || c == 'q') {
                st.preview.is_preview_mode = 0;
                continue;
            }
            if (c == 0x1b) {
                int next = tui_read_byte_after_esc();
                if (next != '[') {
                    st.preview.is_preview_mode = 0;
                    continue;
                }
                int c3 = read_raw_byte();
                int vis_h = tui_rows() - 6;
                if (vis_h < 1) vis_h = 1;
                int body_w = preview_cols() - 10;
                if (c3 == 'A') preview_move_cursor(&st.preview, -1, 0, vis_h, body_w);
                else if (c3 == 'B') preview_move_cursor(&st.preview, 1, 0, vis_h, body_w);
                else if (c3 == 'C') preview_move_cursor(&st.preview, 0, 1, vis_h, body_w);
                else if (c3 == 'D') preview_move_cursor(&st.preview, 0, -1, vis_h, body_w);
                else if (c3 == '5' || c3 == '6') {
                    int c4 = read_raw_byte();
                    if (c4 == '~') {
                        int page = vis_h > 1 ? vis_h : 10;
                        if (c3 == '5') preview_move_cursor(&st.preview, -page, 0, vis_h, body_w);
                        else preview_move_cursor(&st.preview, page, 0, vis_h, body_w);
                    }
                }
                continue;
            }
            continue;
        }

        /* T-016: Move Mode active */
        const MoveMode *cur_mm = file_ops_get_move_mode();
        if (cur_mm && cur_mm->active) {
            if (c == 'y' || c == 'Y') {
                int errors = 0;
                for (size_t i = 0; i < cur_mm->count; i++) {
                    char *dest = file_ops_unique_dest(st.cwd, cur_mm->src_names[i]);
                    char *err = file_ops_exec_move(cur_mm->src_paths[i], dest);
                    if (err) {
                        errors++;
                        free(err);
                    }
                    free(dest);
                }
                char msg[256];
                if (errors > 0) {
                    snprintf(msg, sizeof(msg), "%d error(s) during move", errors);
                } else {
                    snprintf(msg, sizeof(msg), "Moved: %s", cur_mm->label);
                }
                file_ops_clear_move_mode();
                set_status(&st, msg);
                load_entries(&st);
                continue;
            }
            if (c == 0x1b || c == 3) {
                int next = -1;
                if (c == 0x1b) {
                    next = tui_read_byte_after_esc();
                }
                if (next != '[') {
                    file_ops_clear_move_mode();
                    set_status(&st, "Move cancelled");
                    continue;
                }
                int c3 = read_raw_byte();
                if (c3 == 'A') move_selection(&st, -1, 0);
                else if (c3 == 'B') move_selection(&st, 1, 0);
                else if (c3 == 'C') move_selection(&st, 0, 1);
                else if (c3 == 'D') move_selection(&st, 0, -1);
                continue;
            }
            if (c == '\r' || c == '\n') {
                if (st.entry_count > 0 && st.entries[st.sel_index].is_dir) {
                    char full[4096];
                    full_path_of(&st, st.sel_index, full, sizeof(full));
                    snprintf(st.cwd, sizeof(st.cwd), "%s", full);
                    st.search_query[0] = '\0';
                    st.sel_index = 0;
                    load_entries(&st);
                }
            }
            if (c == '\t') {
                char parent[4096];
                snprintf(parent, sizeof(parent), "%s", st.cwd);
                char *slash = strrchr(parent, '/');
                if (slash && slash != parent) {
                    *slash = '\0';
                } else if (slash == parent) {
                    parent[1] = '\0';
                }
                snprintf(st.cwd, sizeof(st.cwd), "%s", parent);
                st.search_query[0] = '\0';
                st.sel_index = 0;
                load_entries(&st);
                continue;
            }
            if (c == '.') {
                st.show_hidden = !st.show_hidden;
                load_entries(&st);
                continue;
            }
            continue;
        }

        if (c == 3 || c == 0x1b) {
            int next = -1;
            if (c == 0x1b) {
                next = tui_read_byte_after_esc();
            }
            if (c == 0x1b && next != '[' && st.search_query[0] != '\0') {
                st.search_query[0] = '\0';
                st.search_active = 0;
                st.sel_index = 0;
                load_entries(&st);
                continue;
            }
            if (next != '[') {
                kill_feh();
                tui_set_resize_callback(NULL);
                g_active_browser_st = NULL;
                g_popup_redraw = NULL;
                free_entries(&st);
                preview_free_content(st.preview.content);
                st.preview.content = NULL;
                tui_exit_alt();
                platform_raw_mode_disable();
                if (strcmp(st.cwd, start_cwd) != 0) {
                    result.kind = BROWSER_RESULT_CD;
                    snprintf(result.path, sizeof(result.path), "%s", st.cwd);
                } else {
                    result.kind = BROWSER_RESULT_QUIT;
                }
                return result;
            }
            int c3 = read_raw_byte();
            if (c3 == 'A') move_selection(&st, -1, 0);
            else if (c3 == 'B') move_selection(&st, 1, 0);
            else if (c3 == 'C') move_selection(&st, 0, 1);
            else if (c3 == 'D') move_selection(&st, 0, -1);
            else if (c3 == '5' || c3 == '6') {
                int c4 = read_raw_byte();
                if (c4 == '~') {
                    int page = tui_rows() - 6;
                    if (page < 1) page = 5;
                    if (c3 == '5') preview_move_cursor(&st.preview, -page, 0, page, preview_cols());
                    else preview_move_cursor(&st.preview, page, 0, page, preview_cols());
                    continue;
                }
            }
            continue;
        }

        if (c == '\t') {
            tui_clear_screen();
            char parent[4096];
            snprintf(parent, sizeof(parent), "%s", st.cwd);
            char *slash = strrchr(parent, '/');
            if (slash && slash != parent) {
                *slash = '\0';
            } else if (slash == parent) {
                parent[1] = '\0';
            }
            snprintf(st.cwd, sizeof(st.cwd), "%s", parent);
            st.search_query[0] = '\0';
            st.sel_index = 0;
            load_entries(&st);
            continue;
        }

        if (c == '\r' || c == '\n') {
            if (st.entry_count == 0) {
                continue;
            }
            const BrowserEntry *e = &st.entries[st.sel_index];
            char full[4096];
            full_path_of(&st, st.sel_index, full, sizeof(full));

            if (e->is_dir) {
                tui_clear_screen();
                snprintf(st.cwd, sizeof(st.cwd), "%s", full);
                st.search_query[0] = '\0';
                st.search_active = 0;
                st.sel_index = 0;
                load_entries(&st);
            } else if (is_image_ext_name(e->name)) {
                if (has_feh()) {
                    open_image_with_feh(full);
                } else {
                    set_status(&st, "feh not installed: sudo apt install feh");
                }
            } else if (is_video_ext(e->name)) {
                show_video_not_supported_popup(&st);
            } else {
                int ret = show_editor_picker(&st, full);
                if (ret < 0) {
                    kill_feh();
                    tui_set_resize_callback(NULL);
                    g_active_browser_st = NULL;
                    g_popup_redraw = NULL;
                    free_entries(&st);
                    preview_free_content(st.preview.content);
                    st.preview.content = NULL;
                    tui_exit_alt();
                    platform_raw_mode_disable();
                    result.kind = BROWSER_RESULT_QUIT;
                    return result;
                }
            }
            continue;
        }

        if (c == ' ') {
            toggle_select_current(&st);
            move_selection(&st, 1, 0);
            continue;
        }

        if (c == 'a' || c == 'A') {
            if (st.select_count == st.entry_count) {
                clear_selection(&st);
            } else {
                for (size_t i = 0; i < st.entry_count; i++) {
                    st.selected[i] = 1;
                }
                st.select_count = st.entry_count;
            }
            continue;
        }

        if (c == '.') {
            st.show_hidden = !st.show_hidden;
            load_entries(&st);
            continue;
        }

        if (c == '/') {
            char prev_query[sizeof(st.search_query)];
            snprintf(prev_query, sizeof(prev_query), "%s", st.search_query);

            st.search_active = 1;
            TuiPopupResult r =
                tui_popup_input_debounced("Search:", st.search_query, 1, NULL, 0, on_search_render_bg,
                                          on_search_change, 120);
            st.search_active = 0;
            if (!r.confirmed) {
                /* Esc di popup membatalkan input dan mengembalikan filter sebelumnya */
                snprintf(st.search_query, sizeof(st.search_query), "%s", prev_query);
            } else {
                snprintf(st.search_query, sizeof(st.search_query), "%s", r.value);
            }
            st.sel_index = 0;
            load_entries(&st);
            continue;
        }

        if (c == 'p' || c == 'P') {
            tui_clear_screen();
            int cols = tui_cols();
            PreviewMode cur = preview_get_mode(st.preview_pref);
            if (cur == PREVIEW_MODE_SPLIT) {
                st.preview_pref = (cols >= SPLIT_THRESHOLD) ? PREVIEW_PREF_OVERLAY : PREVIEW_PREF_AUTO;
            } else {
                st.preview_pref = (cols >= SPLIT_THRESHOLD) ? PREVIEW_PREF_SPLIT : PREVIEW_PREF_AUTO;
            }
            continue;
        }

        if (c == 's' || c == 'S') {
            SortPickResult r = sort_show_picker("ls", st.sort.key, st.sort.dir, tui_rows() - 2);
            if (r.picked) {
                st.sort.key = (LsSortKey)r.key;
                st.sort.dir = r.dir;
                load_entries(&st);
            }
            continue;
        }

        if (c == 'n' || c == 'N') {
            TuiPopupResult r = tui_popup_input("New folder", "", 1, NULL, 0, NULL, NULL);
            if (r.confirmed && r.value[0] != '\0') {
                char full[4096];
                snprintf(full, sizeof(full), "%s/%s", st.cwd, r.value);
                if (mkdir(full, 0755) == 0) {
                    set_status(&st, "Folder created");
                    load_entries(&st);
                } else {
                    set_status(&st, "Could not create folder");
                }
            }
            continue;
        }

        if (c == 't' || c == 'T') {
            TuiPopupResult r = tui_popup_input("New file", "", 1, NULL, 0, NULL, NULL);
            if (r.confirmed && r.value[0] != '\0') {
                char full[4096];
                snprintf(full, sizeof(full), "%s/%s", st.cwd, r.value);
                FILE *f = fopen(full, "a");
                if (f) {
                    fclose(f);
                    set_status(&st, "File created");
                    load_entries(&st);
                } else {
                    set_status(&st, "Could not create file");
                }
            }
            continue;
        }

        if (c == 'r' || c == 'R') {
            if (st.entry_count == 0) {
                continue;
            }
            const BrowserEntry *e = &st.entries[st.sel_index];
            TuiPopupResult r = tui_popup_input("Rename", e->name, 1, NULL, 0, NULL, NULL);
            if (r.confirmed && r.value[0] != '\0') {
                char full[4096];
                full_path_of(&st, st.sel_index, full, sizeof(full));
                char *err = file_ops_exec_rename(full, r.value);
                if (err) {
                    set_status(&st, err);
                    free(err);
                } else {
                    set_status(&st, "Renamed");
                    load_entries(&st);
                }
            }
            continue;
        }

        if (c == 'c' || c == 'C') {
            size_t *indices;
            size_t n = collect_selected(&st, &indices);
            ClipboardEntry *items = malloc((n > 0 ? n : 1) * sizeof(ClipboardEntry));
            for (size_t i = 0; i < n; i++) {
                const BrowserEntry *e = &st.entries[indices[i]];
                full_path_of(&st, indices[i], items[i].src_path, sizeof(items[i].src_path));
                snprintf(items[i].src_name, sizeof(items[i].src_name), "%s", e->name);
                items[i].is_dir = e->is_dir;
            }
            file_ops_set_clipboard(0, items, n);
            free(items);
            free(indices);
            char msg[64];
            snprintf(msg, sizeof(msg), "%zu item%s copied", n, n == 1 ? "" : "s");
            set_status(&st, msg);
            continue;
        }

        if (c == 'x' || c == 'X') {
            size_t *indices;
            size_t n = collect_selected(&st, &indices);
            ClipboardEntry *items = malloc((n > 0 ? n : 1) * sizeof(ClipboardEntry));
            for (size_t i = 0; i < n; i++) {
                const BrowserEntry *e = &st.entries[indices[i]];
                full_path_of(&st, indices[i], items[i].src_path, sizeof(items[i].src_path));
                snprintf(items[i].src_name, sizeof(items[i].src_name), "%s", e->name);
                items[i].is_dir = e->is_dir;
            }
            file_ops_set_clipboard(1, items, n);
            free(items);
            free(indices);
            char msg[64];
            snprintf(msg, sizeof(msg), "%zu item%s cut", n, n == 1 ? "" : "s");
            set_status(&st, msg);
            continue;
        }

        if (c == 'v') {
            const Clipboard *cb = file_ops_get_clipboard();
            if (!cb->active || cb->count == 0) {
                set_status(&st, "Clipboard is empty");
                continue;
            }
            int errors = 0;
            for (size_t i = 0; i < cb->count; i++) {
                char *dest = file_ops_unique_dest(st.cwd, cb->items[i].src_name);
                char *err = cb->is_cut ? file_ops_exec_move(cb->items[i].src_path, dest)
                                       : file_ops_exec_copy(cb->items[i].src_path, dest);
                if (err) {
                    errors++;
                    free(err);
                }
                free(dest);
            }
            if (cb->is_cut) {
                file_ops_clear_clipboard();
            }
            char msg[64];
            snprintf(msg, sizeof(msg), errors == 0 ? "Pasted" : "Pasted with %d error(s)", errors);
            set_status(&st, msg);
            load_entries(&st);
            continue;
        }

        if (c == 'b' || c == 'B') {
            if (st.entry_count == 0) {
                continue;
            }
            char full[4096];
            full_path_of(&st, st.sel_index, full, sizeof(full));
            const char *action = bookmarks_toggle(full);
            char msg[64];
            snprintf(msg, sizeof(msg), "Bookmark %s", action);
            set_status(&st, msg);
            continue;
        }

        if (c == 'd' || c == 'D') {
            size_t *indices;
            size_t n = collect_selected(&st, &indices);
            if (n == 0) {
                free(indices);
                continue;
            }
            char body0[256];
            if (n == 1) {
                snprintf(body0, sizeof(body0), "%s", st.entries[indices[0]].name);
            } else {
                snprintf(body0, sizeof(body0), "%zu items selected", n);
            }
            const char *body[] = {body0, "This will be moved to trash."};
            TuiPopupResult r = tui_popup_input("Delete?", NULL, 0, body, 2, NULL, NULL);
            if (r.confirmed) {
                int errors = 0;
                for (size_t i = 0; i < n; i++) {
                    char full[4096];
                    full_path_of(&st, indices[i], full, sizeof(full));
                    char *err = trash_move_to_trash(full, NULL);
                    if (err) {
                        errors++;
                        free(err);
                    }
                }
                char msg[64];
                snprintf(msg, sizeof(msg), errors == 0 ? "Moved to trash" : "Deleted with %d error(s)", errors);
                set_status(&st, msg);
                load_entries(&st);
            }
            free(indices);
            continue;
        }

        /* T-019: File Ops Log Viewer */
        if (c == 'h' || c == 'H') {
            file_ops_log_viewer_show();
            load_entries(&st);
            continue;
        }

        /* T-016: Move Mode */
        if (c == 'm' || c == 'M') {
            if (st.entry_count == 0) {
                continue;
            }
            size_t *indices = NULL;
            size_t n = collect_selected(&st, &indices);
            char **paths = malloc((n > 0 ? n : 1) * sizeof(char *));
            char **names = malloc((n > 0 ? n : 1) * sizeof(char *));
            for (size_t i = 0; i < n; i++) {
                char full[4096];
                full_path_of(&st, indices[i], full, sizeof(full));
                paths[i] = strdup(full);
                names[i] = strdup(st.entries[indices[i]].name);
            }
            char label[256];
            if (n == 1) {
                snprintf(label, sizeof(label), "%s", names[0]);
            } else {
                snprintf(label, sizeof(label), "%zu items", n);
            }
            file_ops_set_move_mode((const char *const *)paths, (const char *const *)names, n, label);
            for (size_t i = 0; i < n; i++) {
                free(paths[i]);
                free(names[i]);
            }
            free(paths);
            free(names);
            free(indices);
            clear_selection(&st);
            file_ops_clear_clipboard();
            continue;
        }

        /* T-017 & T-018: Key 'o' / 'O' */
        if (c == 'o' || c == 'O') {
            if (st.entry_count > 0) {
                const BrowserEntry *e = &st.entries[st.sel_index];
                char full[4096];
                full_path_of(&st, st.sel_index, full, sizeof(full));
                if (e->is_dir) {
                    preview_update(&st.preview, full);
                    browser_enter_browse(&st);
                } else if (is_image_ext_name(e->name)) {
                    if (has_feh()) {
                        open_image_with_feh(full);
                    } else {
                        set_status(&st, "feh not installed: sudo apt install feh");
                    }
                } else if (is_video_ext(e->name)) {
                    show_video_not_supported_popup(&st);
                } else if (st.preview.content && st.preview.content->kind == PREVIEW_TEXT) {
                    st.preview.is_preview_mode = 1;
                }
            }
            continue;
        }
    }
}

BrowserResult interactive_ls(void) {
    return interactive_browser_run(BROWSE_MODE_LS);
}

BrowserResult interactive_dir(void) {
    return interactive_browser_run(BROWSE_MODE_DIR);
}
