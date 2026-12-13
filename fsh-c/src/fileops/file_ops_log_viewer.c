#include "fileops/file_ops_log_viewer.h"

#include "fileops/file_ops.h"
#include "fileops/file_ops_undo.h"
#include "platform/platform.h"
#include "sort/sort.h"
#include "tui/tui.h"

#include <libgen.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define NR 2

typedef struct {
    char **ids;
    size_t count;
    size_t cap;
} IdSet;

static void idset_init(IdSet *s) {
    s->ids = NULL;
    s->count = 0;
    s->cap = 0;
}

static void idset_free(IdSet *s) {
    for (size_t i = 0; i < s->count; i++) {
        free(s->ids[i]);
    }
    free(s->ids);
    s->ids = NULL;
    s->count = 0;
    s->cap = 0;
}

static int idset_has(const IdSet *s, const char *id) {
    if (!id) return 0;
    for (size_t i = 0; i < s->count; i++) {
        if (strcmp(s->ids[i], id) == 0) return 1;
    }
    return 0;
}

static void idset_add(IdSet *s, const char *id) {
    if (!id || idset_has(s, id)) return;
    if (s->count == s->cap) {
        s->cap = s->cap ? s->cap * 2 : 16;
        s->ids = realloc(s->ids, s->cap * sizeof(char *));
    }
    s->ids[s->count++] = strdup(id);
}

static void idset_remove(IdSet *s, const char *id) {
    if (!id) return;
    for (size_t i = 0; i < s->count; i++) {
        if (strcmp(s->ids[i], id) == 0) {
            free(s->ids[i]);
            for (size_t j = i; j + 1 < s->count; j++) {
                s->ids[j] = s->ids[j + 1];
            }
            s->count--;
            return;
        }
    }
}

static void idset_toggle(IdSet *s, const char *id) {
    if (idset_has(s, id)) {
        idset_remove(s, id);
    } else {
        idset_add(s, id);
    }
}

static void idset_clear(IdSet *s) {
    for (size_t i = 0; i < s->count; i++) {
        free(s->ids[i]);
    }
    s->count = 0;
}

static const char *log_sort_label(LogSort s) {
    if (s.key == LOG_SORT_DATE) {
        return s.dir == SORT_DESC ? "Date newest" : "Date oldest";
    }
    if (s.key == LOG_SORT_KIND) {
        return s.dir == SORT_ASC ? "Kind A>Z" : "Kind Z>A";
    }
    if (s.key == LOG_SORT_STATUS) {
        return s.dir == SORT_ASC ? "Status done" : "Status err";
    }
    return "Date newest";
}

static const char *kind_str_raw(FileOpKind k) {
    switch (k) {
        case FILEOP_COPY: return "copy  ";
        case FILEOP_CUT: return "cut   ";
        case FILEOP_MOVE: return "move  ";
        case FILEOP_RENAME: return "rename";
    }
    return "copy  ";
}

static const char *kind_label_colored(FileOpKind k) {
    switch (k) {
        case FILEOP_COPY: return "\x1b[36;1mcopy  \x1b[0m";
        case FILEOP_CUT: return "\x1b[33;1mcut   \x1b[0m";
        case FILEOP_MOVE: return "\x1b[35;1mmove  \x1b[0m";
        case FILEOP_RENAME: return "\x1b[34;1mrename\x1b[0m";
    }
    return "\x1b[36;1mcopy  \x1b[0m";
}

static const char *status_badge_raw(FileOpStatus s) {
    switch (s) {
        case FILEOP_DONE: return "\xe2\x9c\x93";
        case FILEOP_ERROR: return "\xe2\x9c\x97";
        case FILEOP_PENDING: return "\xe2\x80\xa6";
    }
    return "\xe2\x80\xa6";
}

static const char *status_badge_colored(FileOpStatus s) {
    switch (s) {
        case FILEOP_DONE: return "\x1b[32m\xe2\x9c\x93\x1b[0m";
        case FILEOP_ERROR: return "\x1b[31m\xe2\x9c\x97\x1b[0m";
        case FILEOP_PENDING: return "\x1b[33m\xe2\x80\xa6\x1b[0m";
    }
    return "\x1b[33m\xe2\x80\xa6\x1b[0m";
}

static void homify_path(const char *path, char *out, size_t out_size) {
    const char *home = getenv("HOME");
    if (home && home[0] != '\0' && strncmp(path, home, strlen(home)) == 0) {
        snprintf(out, out_size, "~%s", path + strlen(home));
    } else {
        snprintf(out, out_size, "%s", path);
    }
}

static void fmt_time(long long ts, char *out, size_t out_size) {
    time_t sec = (time_t)(ts / 1000);
    struct tm tm;
    if (!localtime_r(&sec, &tm)) {
        snprintf(out, out_size, "unknown");
        return;
    }
    strftime(out, out_size, "%b %d, %H:%M", &tm);
}

static LogSort g_sort;

static int compare_log_entries(const void *a, const void *b) {
    const FileOp *ea = (const FileOp *)a;
    const FileOp *eb = (const FileOp *)b;
    int cmp = 0;

    if (g_sort.key == LOG_SORT_DATE) {
        if (ea->timestamp < eb->timestamp) cmp = -1;
        else if (ea->timestamp > eb->timestamp) cmp = 1;
        else cmp = 0;
    } else if (g_sort.key == LOG_SORT_KIND) {
        cmp = strcmp(kind_str_raw(ea->kind), kind_str_raw(eb->kind));
    } else if (g_sort.key == LOG_SORT_STATUS) {
        int oa = (ea->status == FILEOP_DONE ? 0 : (ea->status == FILEOP_PENDING ? 1 : 2));
        int ob = (eb->status == FILEOP_DONE ? 0 : (eb->status == FILEOP_PENDING ? 1 : 2));
        cmp = oa - ob;
    }

    if (g_sort.dir == SORT_DESC) {
        cmp = -cmp;
    }
    return cmp;
}

static void sort_ops(FileOp *ops, size_t count, LogSort s) {
    g_sort = s;
    if (count > 1) {
        qsort(ops, count, sizeof(FileOp), compare_log_entries);
    }
}

static int vis_rows(void) {
    int v = tui_rows() - NR - 3;
    return v < 1 ? 1 : v;
}

static void draw_navbar(size_t sel_count) {
    NavRows nr;
    navrows_init(&nr);
    size_t r0 = navrows_add_row(&nr);
    navrows_add_item(&nr, r0, "Nav", "Navigate", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "Ent", "Detail", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "Spc", "Select", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "A", "All", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "U", "Undo", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "X", "Delete", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "Esc", sel_count > 0 ? "Deselect" : "Back", NAV_DEFAULT);
    tui_draw_navbar(&nr);
    navrows_free(&nr);
}

static void draw_bottom(size_t count, size_t sel, size_t scroll_top, const IdSet *selected, LogSort sort) {
    (void)sel;
    int rows = tui_rows();
    int cols = tui_cols();

    char sort_line[256];
    snprintf(sort_line, sizeof(sort_line), "  [\x1b[36;1mS\x1b[0m]\x1b[2m Sort: \x1b[0m\x1b[36m%s\x1b[0m",
             log_sort_label(sort));
    size_t vl = tui_visible_len(sort_line);
    printf("\x1b[%d;1H\x1b[2K%s", rows - 1, sort_line);
    if ((int)vl < cols) {
        printf("%*s", (int)(cols - vl), "");
    }

    char left[256];
    if (count > 0) {
        if (selected->count > 0) {
            snprintf(left, sizeof(left), "  File History  %zu op%s  \x1b[35m%zu sel\x1b[0m",
                     count, count == 1 ? "" : "s", selected->count);
        } else {
            snprintf(left, sizeof(left), "  File History  %zu op%s", count, count == 1 ? "" : "s");
        }
    } else {
        snprintf(left, sizeof(left), "  File History");
    }

    char right[128] = {0};
    int v = vis_rows();
    if ((int)count > v) {
        int more = (int)count - (int)(scroll_top + (size_t)v);
        if (more > 0) {
            snprintf(right, sizeof(right), "\xe2\x86\x93 %d more  ", more);
        } else {
            snprintf(right, sizeof(right), "end  ");
        }
    }

    size_t left_v = tui_visible_len(left);
    size_t right_v = tui_visible_len(right);
    int gap = cols - (int)left_v - (int)right_v;
    if (gap < 0) gap = 0;

    printf("\x1b[%d;1H\x1b[2K\x1b[2m%s%*s%s\x1b[0m", rows, left, gap, "", right);
}

static void draw_log_content(const FileOp *ops, size_t count, size_t sel, size_t scroll_top,
                             const IdSet *selected) {
    int start = NR + 2;
    int cols = tui_cols();
    int v = vis_rows();

    if (count == 0) {
        printf("\x1b[%d;1H\x1b[2K\x1b[2m  (no file operations yet)\x1b[0m", start);
        for (int i = 1; i < v; i++) {
            printf("\x1b[%d;1H\x1b[2K", start + i);
        }
        return;
    }

    for (int i = 0; i < v; i++) {
        int row = start + i;
        printf("\x1b[%d;1H\x1b[2K", row);

        size_t idx = scroll_top + (size_t)i;
        if (idx >= count) {
            continue;
        }

        const FileOp *op = &ops[idx];
        int is_cursor = (idx == sel);
        int is_sel = idset_has(selected, op->id);
        int undoable = file_ops_can_undo(op);

        const char *slash = strrchr(op->src_path, '/');
        const char *src_short = slash ? slash + 1 : op->src_path;

        char name_buf[32];
        size_t name_len = strlen(src_short);
        if (name_len > 26) {
            snprintf(name_buf, sizeof(name_buf), "%.25s\xe2\x80\xa6", src_short);
        } else {
            snprintf(name_buf, sizeof(name_buf), "%-26s", src_short);
        }

        char time_str[64];
        fmt_time(op->timestamp, time_str, sizeof(time_str));
        int time_len = (int)strlen(time_str);

        const char *undo_hint = undoable ? " \xe2\x86\xa9" : "  ";
        int left_w = cols - time_len - 2;
        if (left_w < 10) left_w = 10;

        char raw_left[512];
        snprintf(raw_left, sizeof(raw_left), "  %s %s  %s%s",
                 status_badge_raw(op->status), kind_str_raw(op->kind), name_buf, undo_hint);

        if (is_cursor && is_sel) {
            char *pad_left = tui_pad_or_trim(raw_left, left_w);
            printf("\x1b[45;37;1m%s  %s\x1b[0m", pad_left, time_str);
            free(pad_left);
        } else if (is_cursor) {
            char *pad_left = tui_pad_or_trim(raw_left, left_w);
            printf("\x1b[47;30;1m%s  %s\x1b[0m", pad_left, time_str);
            free(pad_left);
        } else if (is_sel) {
            char *pad_left = tui_pad_or_trim(raw_left, left_w);
            printf("\x1b[35;1m%s  %s\x1b[0m", pad_left, time_str);
            free(pad_left);
        } else {
            char colored_left[512];
            snprintf(colored_left, sizeof(colored_left), " %s %s  %s%s",
                     status_badge_colored(op->status), kind_label_colored(op->kind),
                     name_buf, undoable ? "\x1b[32m \xe2\x86\xa9\x1b[0m" : "\x1b[2m  \x1b[0m");
            size_t c_vl = tui_visible_len(colored_left);
            int pad = cols - (int)c_vl - time_len - 2;
            if (pad < 1) pad = 1;
            printf("%s%*s  \x1b[2m%s\x1b[0m", colored_left, pad, "", time_str);
        }
    }
}

static void render_screen(const FileOp *ops, size_t count, size_t sel, size_t scroll_top,
                          const IdSet *selected, LogSort sort) {
    tui_begin_frame();
    draw_navbar(selected->count);
    draw_log_content(ops, count, sel, scroll_top, selected);
    draw_bottom(count, sel, scroll_top, selected, sort);
    tui_end_frame();
}

static struct {
    FileOp **ops_ptr;
    size_t *count_ptr;
    size_t *sel_ptr;
    size_t *scroll_top_ptr;
    const IdSet *selected;
    LogSort *sort_ptr;
} g_active_log_view_ctx;

static void on_log_view_resize(void) {
    if (g_active_log_view_ctx.ops_ptr && *g_active_log_view_ctx.ops_ptr) {
        tui_clear_screen();
        render_screen(*g_active_log_view_ctx.ops_ptr, *g_active_log_view_ctx.count_ptr,
                      *g_active_log_view_ctx.sel_ptr, *g_active_log_view_ctx.scroll_top_ptr,
                      g_active_log_view_ctx.selected, *g_active_log_view_ctx.sort_ptr);
    }
}

static void show_detail(const FileOp *op) {
    tui_clear_screen();

    NavRows nr;
    navrows_init(&nr);
    size_t r0 = navrows_add_row(&nr);
    int undoable = file_ops_can_undo(op);
    navrows_add_item(&nr, r0, "U", "Undo", undoable ? NAV_YELLOW : NAV_DEFAULT);
    navrows_add_item(&nr, r0, "X", "Delete Entry", NAV_RED);
    navrows_add_item(&nr, r0, "Esc", "Back", NAV_DEFAULT);
    tui_draw_navbar(&nr);
    navrows_free(&nr);

    int start = NR + 2;
    int v = tui_rows() - NR - 2;

    char time_str[64];
    fmt_time(op->timestamp, time_str, sizeof(time_str));

    char from_hom[4096];
    homify_path(op->src_path, from_hom, sizeof(from_hom));
    char dest_hom[4096];
    homify_path(op->dest_path, dest_hom, sizeof(dest_hom));

    const char *kind_uc = (op->kind == FILEOP_COPY ? "COPY" :
                           (op->kind == FILEOP_CUT ? "CUT" :
                            (op->kind == FILEOP_MOVE ? "MOVE" : "RENAME")));

    int cur_r = start;
    printf("\x1b[%d;1H\x1b[2K", cur_r++);
    printf("\x1b[%d;1H\x1b[2K  %s  %s  \x1b[2m%s\x1b[0m", cur_r++, kind_label_colored(op->kind),
           status_badge_colored(op->status), time_str);
    printf("\x1b[%d;1H\x1b[2K  \x1b[2mid: %s\x1b[0m", cur_r++, op->id);
    printf("\x1b[%d;1H\x1b[2K", cur_r++);
    printf("\x1b[%d;1H\x1b[2K  \x1b[2mfrom\x1b[0m", cur_r++);
    printf("\x1b[%d;1H\x1b[2K  %s", cur_r++, from_hom);
    printf("\x1b[%d;1H\x1b[2K", cur_r++);

    if (op->kind == FILEOP_RENAME) {
        printf("\x1b[%d;1H\x1b[2K  \x1b[2mrenamed to\x1b[0m", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  %s", cur_r++, op->dest_name);
    } else {
        printf("\x1b[%d;1H\x1b[2K  \x1b[2mto\x1b[0m", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  %s", cur_r++, dest_hom);
    }
    printf("\x1b[%d;1H\x1b[2K", cur_r++);
    printf("\x1b[%d;1H\x1b[2K  \x1b[2mtype:  \x1b[0m%s", cur_r++, op->is_dir ? "directory" : "file");

    if (undoable) {
        printf("\x1b[%d;1H\x1b[2K", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[32m\xe2\x86\xa9 undo available\x1b[0m  \x1b[2m\xe2\x80\x94  press U to undo\x1b[0m", cur_r++);
    } else if (op->status == FILEOP_DONE) {
        printf("\x1b[%d;1H\x1b[2K", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2m\xe2\x86\xa9 undo not available  (files may have moved or been deleted)\x1b[0m", cur_r++);
    }

    if (op->status == FILEOP_ERROR && op->error[0] != '\0') {
        printf("\x1b[%d;1H\x1b[2K", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[31merror: %s\x1b[0m", cur_r++, op->error);
    }

    for (int i = cur_r; i < start + v; i++) {
        printf("\x1b[%d;1H\x1b[2K", i);
    }

    tui_draw_bottom_bar(kind_uc, "");
    fflush(stdout);

    for (;;) {
        int c = tui_read_byte();
        if (c < 0) continue;
        if (c == 0x1b) {
            int next = tui_read_byte_after_esc();
            if (next != '[') {
                return;
            }
            (void)tui_read_byte();
            continue;
        }
        if (c == 'q' || c == 3) {
            return;
        }
        /* Handled by caller */
        return;
    }
}

static void show_undo_confirm(const FileOp *op, int *out_performed) {
    *out_performed = 0;
    int undoable = file_ops_can_undo(op);

    tui_clear_screen();

    NavRows nr;
    navrows_init(&nr);
    size_t r0 = navrows_add_row(&nr);
    if (undoable) {
        navrows_add_item(&nr, r0, "Y", "Confirm Undo", NAV_YELLOW);
        navrows_add_item(&nr, r0, "N/Esc", "Cancel", NAV_GREEN);
    } else {
        navrows_add_item(&nr, r0, "Esc", "Back", NAV_GREEN);
    }
    tui_draw_navbar(&nr);
    navrows_free(&nr);

    int start = 3;

    char from_hom[4096];
    homify_path(op->src_path, from_hom, sizeof(from_hom));
    char dest_hom[4096];
    homify_path(op->dest_path, dest_hom, sizeof(dest_hom));

    const char *kind_uc = (op->kind == FILEOP_COPY ? "COPY" :
                           (op->kind == FILEOP_CUT ? "CUT" :
                            (op->kind == FILEOP_MOVE ? "MOVE" : "RENAME")));

    int cur_r = start;
    if (!undoable) {
        printf("\x1b[%d;1H\x1b[2K  \x1b[31;1mCannot undo this operation\x1b[0m", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2mFiles may have been moved, renamed, or deleted since this operation.\x1b[0m", cur_r++);
        printf("\x1b[%d;1H\x1b[2K", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2moperation: \x1b[0m%s", cur_r++, kind_uc);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2mfrom:      \x1b[0m%s", cur_r++, from_hom);
        if (op->kind == FILEOP_RENAME) {
            printf("\x1b[%d;1H\x1b[2K  \x1b[2mto:        \x1b[0m%s", cur_r++, op->dest_name);
        } else {
            printf("\x1b[%d;1H\x1b[2K  \x1b[2mto:        \x1b[0m%s", cur_r++, dest_hom);
        }
        tui_draw_bottom_bar("Undo not available", "");
    } else {
        printf("\x1b[%d;1H\x1b[2K  \x1b[33;1mUndo: %s\x1b[0m", cur_r++, kind_uc);
        printf("\x1b[%d;1H\x1b[2K", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2mwhat will happen:\x1b[0m", cur_r++);
        if (op->kind == FILEOP_COPY) {
            printf("\x1b[%d;1H\x1b[2K  Delete copy at: %s", cur_r++, dest_hom);
        } else if (op->kind == FILEOP_MOVE || op->kind == FILEOP_CUT) {
            printf("\x1b[%d;1H\x1b[2K  Move back to: %s", cur_r++, from_hom);
        } else if (op->kind == FILEOP_RENAME) {
            printf("\x1b[%d;1H\x1b[2K  Rename back to: %s", cur_r++, op->src_name);
        }
        printf("\x1b[%d;1H\x1b[2K", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2moriginal operation:\x1b[0m", cur_r++);
        printf("\x1b[%d;1H\x1b[2K  \x1b[2mfrom: \x1b[0m%s", cur_r++, from_hom);
        if (op->kind == FILEOP_RENAME) {
            printf("\x1b[%d;1H\x1b[2K  \x1b[2mto:   \x1b[0m%s", cur_r++, op->dest_name);
        } else {
            printf("\x1b[%d;1H\x1b[2K  \x1b[2mto:   \x1b[0m%s", cur_r++, dest_hom);
        }
        if (op->kind == FILEOP_COPY) {
            printf("\x1b[%d;1H\x1b[2K", cur_r++);
            printf("\x1b[%d;1H\x1b[2K  \x1b[33mwarning: this will permanently delete the copied file/folder\x1b[0m", cur_r++);
        }
        tui_draw_bottom_bar("Undo operation?", "");
    }
    fflush(stdout);

    for (;;) {
        int c = tui_read_byte();
        if (c < 0) continue;
        if (!undoable) {
            if (c == 0x1b || c == 3 || c == 'n' || c == 'N' || c == '\r' || c == '\n') {
                return;
            }
            continue;
        }
        if (c == 'y' || c == 'Y') {
            char *err = file_ops_perform_undo(op);
            if (!err) {
                file_ops_delete_log_entry(op->id);
                *out_performed = 1;
            } else {
                /* Show error */
                tui_clear_screen();
                printf("\x1b[3;1H\x1b[31;1m  Undo failed\x1b[0m");
                printf("\x1b[4;1H\x1b[31m  %s\x1b[0m", err);
                printf("\x1b[6;1H  Press any key to continue...");
                fflush(stdout);
                free(err);
                tui_read_byte();
            }
            return;
        }
        if (c == 'n' || c == 'N' || c == 0x1b || c == 3) {
            return;
        }
    }
}

void file_ops_log_viewer_show(void) {
    file_ops_load_log();
    size_t raw_count = 0;
    const FileOp *raw_ops = file_ops_log(&raw_count);

    if (!isatty(STDIN_FILENO) || !isatty(STDOUT_FILENO)) {
        return;
    }

    platform_raw_mode_enable();
    tui_enter_alt();
    tui_clear_screen();

    FileOp *ops = NULL;
    size_t count = raw_count;
    if (count > 0) {
        ops = malloc(count * sizeof(FileOp));
        memcpy(ops, raw_ops, count * sizeof(FileOp));
    }

    LogSort sort = DEFAULT_LOG_SORT;
    sort_ops(ops, count, sort);

    size_t sel = 0;
    size_t scroll_top = 0;
    IdSet selected;
    idset_init(&selected);

    g_active_log_view_ctx.ops_ptr = &ops;
    g_active_log_view_ctx.count_ptr = &count;
    g_active_log_view_ctx.sel_ptr = &sel;
    g_active_log_view_ctx.scroll_top_ptr = &scroll_top;
    g_active_log_view_ctx.selected = &selected;
    g_active_log_view_ctx.sort_ptr = &sort;
    tui_set_resize_callback(on_log_view_resize);

    for (;;) {
        int v = vis_rows();
        if (sel < scroll_top) {
            scroll_top = sel;
        }
        if (sel >= scroll_top + (size_t)v) {
            scroll_top = sel - (size_t)v + 1;
        }

        render_screen(ops, count, sel, scroll_top, &selected, sort);

        int c = tui_read_byte();
        if (c < 0) continue;

        if (c == 0x1b) {
            int next = tui_read_byte_after_esc();
            if (next != '[') {
                if (selected.count > 0) {
                    idset_clear(&selected);
                    continue;
                }
                break;
            }
            int c3 = tui_read_byte();
            if (c3 == 'A') {
                if (sel > 0) sel--;
            } else if (c3 == 'B') {
                if (count > 0 && sel + 1 < count) sel++;
            }
            continue;
        }

        if (c == 3 || c == 'q') {
            break;
        }

        if (c == ' ') {
            if (count > 0 && sel < count) {
                idset_toggle(&selected, ops[sel].id);
            }
            continue;
        }

        if (c == 'a' || c == 'A') {
            if (selected.count == count) {
                idset_clear(&selected);
            } else {
                idset_clear(&selected);
                for (size_t i = 0; i < count; i++) {
                    idset_add(&selected, ops[i].id);
                }
            }
            continue;
        }

        if (c == 's' || c == 'S') {
            SortPickResult r = sort_show_picker("log", sort.key, sort.dir, tui_rows() - 2);
            if (r.picked) {
                sort.key = (LogSortKey)r.key;
                sort.dir = r.dir;
                char prev_id[32] = {0};
                if (count > 0 && sel < count) {
                    snprintf(prev_id, sizeof(prev_id), "%s", ops[sel].id);
                }
                sort_ops(ops, count, sort);
                if (prev_id[0] != '\0') {
                    for (size_t i = 0; i < count; i++) {
                        if (strcmp(ops[i].id, prev_id) == 0) {
                            sel = i;
                            break;
                        }
                    }
                }
            }
            tui_clear_screen();
            continue;
        }

        if (c == 'x' || c == 'X') {
            if (count == 0) continue;
            size_t del_count = selected.count > 0 ? selected.count : 1;
            char title[64];
            if (del_count > 1) {
                snprintf(title, sizeof(title), "DELETE %zu ENTRIES?", del_count);
            } else {
                snprintf(title, sizeof(title), "DELETE ENTRY?");
            }

            TuiPopupResult r = tui_popup_input(title, NULL, 0, NULL, 0, NULL, NULL);
            if (r.confirmed) {
                if (selected.count > 0) {
                    file_ops_delete_log_entries((const char *const *)selected.ids, selected.count);
                    idset_clear(&selected);
                } else if (sel < count) {
                    file_ops_delete_log_entry(ops[sel].id);
                }
                file_ops_load_log();
                raw_ops = file_ops_log(&raw_count);
                free(ops);
                count = raw_count;
                ops = count > 0 ? malloc(count * sizeof(FileOp)) : NULL;
                if (count > 0) {
                    memcpy(ops, raw_ops, count * sizeof(FileOp));
                    sort_ops(ops, count, sort);
                }
                if (sel >= count && count > 0) {
                    sel = count - 1;
                }
            }
            tui_clear_screen();
            continue;
        }

        if (c == 'u' || c == 'U') {
            if (count > 0 && sel < count) {
                int performed = 0;
                show_undo_confirm(&ops[sel], &performed);
                if (performed) {
                    file_ops_load_log();
                    raw_ops = file_ops_log(&raw_count);
                    free(ops);
                    count = raw_count;
                    ops = count > 0 ? malloc(count * sizeof(FileOp)) : NULL;
                    if (count > 0) {
                        memcpy(ops, raw_ops, count * sizeof(FileOp));
                        sort_ops(ops, count, sort);
                    }
                    idset_clear(&selected);
                    if (sel >= count && count > 0) {
                        sel = count - 1;
                    }
                }
            }
            tui_clear_screen();
            continue;
        }

        if (c == '\r' || c == '\n') {
            if (count > 0 && sel < count) {
                show_detail(&ops[sel]);
            }
            tui_clear_screen();
            continue;
        }
    }

    tui_set_resize_callback(NULL);
    memset(&g_active_log_view_ctx, 0, sizeof(g_active_log_view_ctx));
    idset_free(&selected);
    free(ops);
    tui_clear_screen();
    tui_exit_alt();
    platform_raw_mode_disable();
}
