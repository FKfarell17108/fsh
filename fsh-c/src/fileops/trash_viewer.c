#include "fileops/trash_viewer.h"

#include "fileops/trash.h"
#include "platform/platform.h"
#include "sort/sort.h"
#include "tui/tui.h"
#include "util/strbuf.h"

#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define ENTRY_H 2
#define NR 3

typedef struct {
    char **items;
    size_t count;
    size_t capacity;
} IdSet;

static int idset_has(const IdSet *s, const char *id) {
    for (size_t i = 0; i < s->count; i++) {
        if (strcmp(s->items[i], id) == 0) {
            return 1;
        }
    }
    return 0;
}

static void idset_toggle(IdSet *s, const char *id) {
    for (size_t i = 0; i < s->count; i++) {
        if (strcmp(s->items[i], id) == 0) {
            free(s->items[i]);
            for (size_t j = i; j + 1 < s->count; j++) {
                s->items[j] = s->items[j + 1];
            }
            s->count--;
            return;
        }
    }
    if (s->count == s->capacity) {
        s->capacity = s->capacity ? s->capacity * 2 : 16;
        s->items = realloc(s->items, s->capacity * sizeof(char *));
    }
    s->items[s->count++] = strdup(id);
}

static void idset_clear(IdSet *s) {
    for (size_t i = 0; i < s->count; i++) {
        free(s->items[i]);
    }
    s->count = 0;
}

static void idset_free(IdSet *s) {
    idset_clear(s);
    free(s->items);
    s->items = NULL;
    s->capacity = 0;
}

static const char *trash_sort_label(TrashSort s) {
    if (s.key == TRASH_SORT_DATE) {
        return s.dir == SORT_DESC ? "Date newest" : "Date oldest";
    }
    if (s.key == TRASH_SORT_NAME) {
        return s.dir == SORT_ASC ? "Name A>Z" : "Name Z>A";
    }
    if (s.key == TRASH_SORT_SIZE) {
        return s.dir == SORT_DESC ? "Size large" : "Size small";
    }
    if (s.key == TRASH_SORT_TYPE) {
        return s.dir == SORT_ASC ? "Type dir" : "Type file";
    }
    return "Default";
}

static TrashSort g_trash_sort;

static long long get_entry_size(const TrashEntry *e) {
    char path[4096];
    snprintf(path, sizeof(path), "%s/%s", trash_dir(), e->id);
    struct stat st;
    if (stat(path, &st) == 0) {
        return (long long)st.st_size;
    }
    return 0;
}

static int compare_trash_entries(const void *a, const void *b) {
    const TrashEntry *ea = (const TrashEntry *)a;
    const TrashEntry *eb = (const TrashEntry *)b;

    if (g_trash_sort.key == TRASH_SORT_DATE) {
        if (ea->trashed_at != eb->trashed_at) {
            return g_trash_sort.dir == SORT_DESC
                       ? (eb->trashed_at > ea->trashed_at ? 1 : -1)
                       : (ea->trashed_at > eb->trashed_at ? 1 : -1);
        }
    } else if (g_trash_sort.key == TRASH_SORT_NAME) {
        int c = strcasecmp(ea->name, eb->name);
        if (c != 0) {
            return g_trash_sort.dir == SORT_ASC ? c : -c;
        }
    } else if (g_trash_sort.key == TRASH_SORT_SIZE) {
        long long sa = get_entry_size(ea);
        long long sb = get_entry_size(eb);
        if (sa != sb) {
            return g_trash_sort.dir == SORT_DESC ? (sb > sa ? 1 : -1) : (sa > sb ? 1 : -1);
        }
    } else if (g_trash_sort.key == TRASH_SORT_TYPE) {
        int c = eb->is_dir - ea->is_dir;
        if (c != 0) {
            return g_trash_sort.dir == SORT_ASC ? c : -c;
        }
    }
    return 0;
}

static void sort_trash_entries(TrashEntry *entries, size_t count, TrashSort sort) {
    g_trash_sort = sort;
    if (count > 1) {
        qsort(entries, count, sizeof(TrashEntry), compare_trash_entries);
    }
}

static int vis_entries(void) {
    int v = (tui_rows() - NR - 3) / ENTRY_H;
    return v < 1 ? 1 : v;
}

static void homify_path(const char *p, char *out, size_t out_size) {
    const char *home = getenv("HOME");
    if (home && home[0] != '\0' && strncmp(p, home, strlen(home)) == 0) {
        snprintf(out, out_size, "~%s", p + strlen(home));
    } else {
        snprintf(out, out_size, "%s", p);
    }
}

static void fmt_trash_date(long long ts, char *out, size_t out_size) {
    time_t sec = (time_t)(ts / 1000);
    struct tm tmv;
    localtime_r(&sec, &tmv);
    strftime(out, out_size, "%b %e, %H:%M", &tmv);
}

static void draw_navbar(size_t sel_count) {
    NavRows nr;
    navrows_init(&nr);

    size_t r0 = navrows_add_row(&nr);
    navrows_add_item(&nr, r0, "Nav", "Navigate", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "Spc", "Select", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "A", "Select All", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "Ent", "Preview", NAV_DEFAULT);

    size_t r1 = navrows_add_row(&nr);
    navrows_add_item(&nr, r1, "R", "Restore", NAV_GREEN);
    navrows_add_item(&nr, r1, "X", "Delete Forever", NAV_RED);
    navrows_add_item(&nr, r1, "D", "Empty Trash", NAV_RED);
    navrows_add_item(&nr, r1, "Esc", sel_count > 0 ? "Deselect" : "Quit", NAV_DEFAULT);

    tui_draw_navbar(&nr);
    navrows_free(&nr);
}

static void draw_bottom(const TrashEntry *entries, size_t count, size_t sel, size_t scroll_top,
                        const IdSet *selected, TrashSort sort) {
    (void)sel;
    int cols = tui_cols();
    int rows = tui_rows();
    int v = vis_entries();

    /* Minibar on row rows-1 */
    char sort_line[256];
    snprintf(sort_line, sizeof(sort_line), "  [\x1b[36;1mS\x1b[0m]\x1b[2m Sort: \x1b[0m\x1b[36m%s\x1b[0m",
             trash_sort_label(sort));
    printf("\x1b[%d;1H\x1b[2K%s", rows - 1, sort_line);

    /* Bottom bar on row rows */
    size_t dirs = 0;
    for (size_t i = 0; i < count; i++) {
        if (entries[i].is_dir) {
            dirs++;
        }
    }
    size_t files = count - dirs;

    char left[256];
    char sel_part[64] = {0};
    if (selected->count > 0) {
        snprintf(sel_part, sizeof(sel_part), "  \x1b[35m%zu sel\x1b[0m", selected->count);
    }
    snprintf(left, sizeof(left), "  \x1b[2mTrash  %zud  %zuf%s\x1b[0m", dirs, files, sel_part);

    char right[64] = {0};
    if (count > (size_t)v) {
        if (scroll_top + (size_t)v < count) {
            size_t more = count - (scroll_top + (size_t)v);
            snprintf(right, sizeof(right), "\x1b[2m\xe2\x86\x93 %zu more  \x1b[0m", more);
        } else {
            snprintf(right, sizeof(right), "\x1b[2mend  \x1b[0m");
        }
    }

    size_t vl_left = tui_visible_len(left);
    size_t vl_right = tui_visible_len(right);
    int gap = cols - (int)vl_left - (int)vl_right;
    if (gap < 0) {
        gap = 0;
    }

    printf("\x1b[%d;1H\x1b[2K%s%*s%s", rows, left, gap, "", right);
    fflush(stdout);
}

static void draw_content(const TrashEntry *entries, size_t count, size_t sel, size_t scroll_top,
                         const IdSet *selected) {
    int start = NR + 2;
    int cols = tui_cols();
    int v = vis_entries();

    if (count == 0) {
        printf("\x1b[%d;1H\x1b[2K\x1b[2m  (trash is empty)\x1b[0m", start);
        for (int i = 1; i < v * ENTRY_H; i++) {
            printf("\x1b[%d;1H\x1b[2K", start + i);
        }
        return;
    }

    for (int i = 0; i < v; i++) {
        int row1 = start + i * ENTRY_H;
        int row2 = row1 + 1;
        printf("\x1b[%d;1H\x1b[2K", row1);
        printf("\x1b[%d;1H\x1b[2K", row2);

        size_t idx = scroll_top + (size_t)i;
        if (idx >= count) {
            continue;
        }

        const TrashEntry *e = &entries[idx];
        int is_cursor = (idx == sel);
        int is_sel = idset_has(selected, e->id);

        const char *icon = e->is_dir ? "\xe2\x96\xb8" : "\xc2\xb7";
        char date[64];
        fmt_trash_date(e->trashed_at, date, sizeof(date));

        char from_homified[4096];
        homify_path(e->original_path, from_homified, sizeof(from_homified));

        char from_str[4200];
        snprintf(from_str, sizeof(from_str), "from: %s", from_homified);

        char raw_name[1024];
        snprintf(raw_name, sizeof(raw_name), "  %s %s%s", icon, e->name, e->is_dir ? "/" : "");

        int date_len = (int)strlen(date);
        int from_max_w = cols - date_len - 8;
        if (from_max_w < 4) {
            from_max_w = 4;
        }

        char *from_tr = tui_pad_or_trim(from_str, from_max_w);
        char info_raw[4500];
        int from_len = (int)tui_visible_len(from_tr);
        int pad = cols - 4 - from_len - date_len - 2;
        if (pad < 0) {
            pad = 0;
        }
        snprintf(info_raw, sizeof(info_raw), "    %s%*s  %s", from_tr, pad, "", date);
        free(from_tr);

        char *name_line = tui_pad_or_trim(raw_name, cols);
        char *info_line = tui_pad_or_trim(info_raw, cols);

        if (is_cursor && is_sel) {
            printf("\x1b[%d;1H\x1b[45;37;1m%s\x1b[0m", row1, name_line);
            printf("\x1b[%d;1H\x1b[45;37;1m%s\x1b[0m", row2, info_line);
        } else if (is_cursor) {
            printf("\x1b[%d;1H\x1b[47;30;1m%s\x1b[0m", row1, name_line);
            printf("\x1b[%d;1H\x1b[47;2;30m%s\x1b[0m", row2, info_line);
        } else if (is_sel) {
            printf("\x1b[%d;1H\x1b[35;1m%s\x1b[0m", row1, name_line);
            printf("\x1b[%d;1H\x1b[35m%s\x1b[0m", row2, info_line);
        } else {
            const char *icon_color = e->is_dir ? "\x1b[34m" : "\x1b[90m";
            printf("\x1b[%d;1H  %s%s\x1b[0m \x1b[37m%s%s\x1b[0m", row1, icon_color, icon, e->name,
                   e->is_dir ? "/" : "");
            printf("\x1b[%d;1H\x1b[2m%s\x1b[0m", row2, info_line);
        }

        free(name_line);
        free(info_line);
    }
}

static void render_screen(const TrashEntry *entries, size_t count, size_t sel, size_t scroll_top,
                          const IdSet *selected, TrashSort sort) {
    tui_begin_frame();
    draw_navbar(selected->count);
    draw_content(entries, count, sel, scroll_top, selected);
    draw_bottom(entries, count, sel, scroll_top, selected, sort);
    tui_end_frame();
}

/* Browse Directory inside Trash (T-014) */
typedef struct {
    char name[512];
    int is_dir;
} BrowseEntry;

static int compare_browse_entries(const void *a, const void *b) {
    const BrowseEntry *ea = (const BrowseEntry *)a;
    const BrowseEntry *eb = (const BrowseEntry *)b;
    if (ea->is_dir != eb->is_dir) {
        return eb->is_dir - ea->is_dir;
    }
    return strcasecmp(ea->name, eb->name);
}

static struct {
    TrashEntry **entries_ptr;
    size_t *count_ptr;
    size_t *sel_ptr;
    size_t *scroll_top_ptr;
    const IdSet *selected_ptr;
    TrashSort *sort_ptr;
} g_active_trash_ctx;

static void on_trash_resize(void) {
    if (g_active_trash_ctx.entries_ptr && *g_active_trash_ctx.entries_ptr) {
        tui_clear_screen();
        render_screen(*g_active_trash_ctx.entries_ptr, *g_active_trash_ctx.count_ptr,
                      *g_active_trash_ctx.sel_ptr, *g_active_trash_ctx.scroll_top_ptr,
                      g_active_trash_ctx.selected_ptr, *g_active_trash_ctx.sort_ptr);
    }
}

static void browse_file_screen(const char *file_path, const char *name) {
    tui_clear_screen();
    NavRows nr;
    navrows_init(&nr);
    size_t r0 = navrows_add_row(&nr);
    navrows_add_item(&nr, r0, "Esc", "Back", NAV_DEFAULT);
    tui_draw_navbar(&nr);
    navrows_free(&nr);

    int rows = tui_rows();
    int cols = tui_cols();
    int v = rows - 4;
    if (v < 1) {
        v = 1;
    }

    FILE *f = fopen(file_path, "r");
    if (!f) {
        printf("\x1b[4;1H\x1b[2K\x1b[2m  (cannot open file)\x1b[0m");
    } else {
        char line_buf[4096];
        int ln = 0;
        while (ln < v && fgets(line_buf, sizeof(line_buf), f)) {
            size_t len = strlen(line_buf);
            while (len > 0 && (line_buf[len - 1] == '\n' || line_buf[len - 1] == '\r')) {
                line_buf[--len] = '\0';
            }
            char *trimmed = tui_pad_or_trim(line_buf, cols - 4);
            printf("\x1b[%d;1H\x1b[2K  %s", 4 + ln, trimmed);
            free(trimmed);
            ln++;
        }
        fclose(f);
    }
    tui_draw_bottom_bar(name, "");
    fflush(stdout);

    for (;;) {
        int c = tui_read_byte();
        if (c < 0) {
            continue;
        }
        if (c == 0x1b) {
            int c2 = tui_read_byte_after_esc();
            if (c2 == '[') {
                tui_read_byte();
                continue;
            }
            return;
        }
        if (c == 3 || c == 'q') {
            return;
        }
    }
}

static void browse_dir_screen(const char *dir_path, const char *label) {
    BrowseEntry *entries = NULL;
    size_t count = 0;
    size_t capacity = 0;

    DIR *d = opendir(dir_path);
    if (d) {
        struct dirent *de;
        while ((de = readdir(d)) != NULL) {
            if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) {
                continue;
            }
            if (count == capacity) {
                capacity = capacity ? capacity * 2 : 32;
                entries = realloc(entries, capacity * sizeof(BrowseEntry));
            }
            snprintf(entries[count].name, sizeof(entries[count].name), "%s", de->d_name);
            char subpath[4096];
            snprintf(subpath, sizeof(subpath), "%s/%s", dir_path, de->d_name);
            struct stat st;
            entries[count].is_dir = (stat(subpath, &st) == 0 && S_ISDIR(st.st_mode));
            count++;
        }
        closedir(d);
    }

    if (count > 1) {
        qsort(entries, count, sizeof(BrowseEntry), compare_browse_entries);
    }

    size_t sel = 0;
    size_t scroll_top = 0;
    tui_clear_screen();

    for (;;) {
        tui_begin_frame();
        NavRows nr;
        navrows_init(&nr);
        size_t r0 = navrows_add_row(&nr);
        navrows_add_item(&nr, r0, "Nav", "Navigate", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Ent", "Open", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "Esc", "Back", NAV_DEFAULT);
        tui_draw_navbar(&nr);
        navrows_free(&nr);

        int rows = tui_rows();
        int cols = tui_cols();
        int v = rows - 4;
        if (v < 1) {
            v = 1;
        }

        if (sel < scroll_top) {
            scroll_top = sel;
        }
        if (sel >= scroll_top + (size_t)v) {
            scroll_top = sel - (size_t)v + 1;
        }

        if (count == 0) {
            printf("\x1b[4;1H\x1b[2K\x1b[2m  (empty directory)\x1b[0m");
        } else {
            for (int i = 0; i < v; i++) {
                size_t idx = scroll_top + (size_t)i;
                printf("\x1b[%d;1H\x1b[2K", 4 + i);
                if (idx >= count) {
                    continue;
                }
                const BrowseEntry *e = &entries[idx];
                int is_active = (idx == sel);
                char line[1024];
                snprintf(line, sizeof(line), " %s %s%s", e->is_dir ? "\xe2\x96\xb8" : " ", e->name,
                         e->is_dir ? "/" : "");
                char *padded = tui_pad_or_trim(line, cols);
                if (is_active) {
                    printf("\x1b[47;30;1m%s\x1b[0m", padded);
                } else if (e->is_dir) {
                    printf("\x1b[34m%s\x1b[0m", padded);
                } else {
                    printf("\x1b[37m%s\x1b[0m", padded);
                }
                free(padded);
            }
        }

        char right[64] = {0};
        if (count > (size_t)v) {
            if (scroll_top + (size_t)v < count) {
                snprintf(right, sizeof(right), "\xe2\x86\x93 %zu more", count - (scroll_top + (size_t)v));
            } else {
                snprintf(right, sizeof(right), "end");
            }
        }
        tui_draw_bottom_bar(label, right);
        tui_end_frame();

        int c = tui_read_byte();
        if (c < 0) {
            continue;
        }
        if (c == 0x1b) {
            int c2 = tui_read_byte_after_esc();
            if (c2 != '[') {
                break;
            }
            int c3 = tui_read_byte();
            if (c3 == 'A') {
                if (sel > 0) sel--;
            } else if (c3 == 'B') {
                if (sel + 1 < count) sel++;
            }
            continue;
        }
        if (c == 3 || c == 'q') {
            break;
        }
        if (c == '\r' || c == '\n') {
            if (count == 0) {
                continue;
            }
            const BrowseEntry *e = &entries[sel];
            char subpath[4096];
            snprintf(subpath, sizeof(subpath), "%s/%s", dir_path, e->name);
            char sublabel[1024];
            snprintf(sublabel, sizeof(sublabel), "%s/%s", label, e->name);
            if (e->is_dir) {
                browse_dir_screen(subpath, sublabel);
                tui_clear_screen();
            } else {
                browse_file_screen(subpath, e->name);
                tui_clear_screen();
            }
        }
    }

    free(entries);
}

/* Preview Modal (T-014) */
static int show_preview_modal(const TrashEntry *entry) {
    char path[4096];
    snprintf(path, sizeof(path), "%s/%s", trash_dir(), entry->id);
    tui_clear_screen();

    for (;;) {
        tui_begin_frame();
        NavRows nr;
        navrows_init(&nr);
        size_t r0 = navrows_add_row(&nr);
        navrows_add_item(&nr, r0, "Esc", "Back", NAV_DEFAULT);
        navrows_add_item(&nr, r0, "R", "Restore", NAV_GREEN);
        navrows_add_item(&nr, r0, "X", "Delete Forever", NAV_RED);
        if (entry->is_dir) {
            navrows_add_item(&nr, r0, "O", "Browse Dir", NAV_CYAN);
        }
        tui_draw_navbar(&nr);
        navrows_free(&nr);

        int rows = tui_rows();
        int cols = tui_cols();
        int v = rows - 4;
        if (v < 2) {
            v = 2;
        }

        int ln = 0;
        printf("\x1b[%d;1H\x1b[2K\x1b[1m  %s %s%s\x1b[0m", 3 + ln, entry->is_dir ? "dir " : "file",
               entry->name, entry->is_dir ? "/" : "");
        ln++;

        char sep[128];
        int sep_len = cols - 2 < 60 ? cols - 2 : 60;
        if (sep_len < 1) sep_len = 1;
        memset(sep, '-', (size_t)sep_len);
        sep[sep_len] = '\0';
        printf("\x1b[%d;1H\x1b[2K\x1b[2m  %s\x1b[0m", 3 + ln, sep);
        ln++;

        if (entry->is_dir) {
            DIR *d = opendir(path);
            if (!d) {
                printf("\x1b[%d;1H\x1b[2K\x1b[31m  cannot read directory\x1b[0m", 3 + ln++);
            } else {
                struct dirent *de;
                int shown = 0;
                while ((de = readdir(d)) != NULL && ln < v) {
                    if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) {
                        continue;
                    }
                    char subpath[4096];
                    snprintf(subpath, sizeof(subpath), "%s/%s", path, de->d_name);
                    struct stat st;
                    int is_d = (stat(subpath, &st) == 0 && S_ISDIR(st.st_mode));
                    if (is_d) {
                        printf("\x1b[%d;1H\x1b[2K  \x1b[34m\xe2\x96\xb8 %s/\x1b[0m", 3 + ln++, de->d_name);
                    } else {
                        printf("\x1b[%d;1H\x1b[2K    \x1b[37m%s\x1b[0m", 3 + ln++, de->d_name);
                    }
                    shown++;
                }
                if (shown == 0) {
                    printf("\x1b[%d;1H\x1b[2K\x1b[2m  (empty directory)\x1b[0m", 3 + ln++);
                }
                closedir(d);
            }
        } else {
            FILE *f = fopen(path, "r");
            if (!f) {
                printf("\x1b[%d;1H\x1b[2K\x1b[2m  (binary file)\x1b[0m", 3 + ln++);
            } else {
                char line_buf[4096];
                int count_lines = 0;
                while (fgets(line_buf, sizeof(line_buf), f) && ln < v) {
                    size_t len = strlen(line_buf);
                    while (len > 0 && (line_buf[len - 1] == '\n' || line_buf[len - 1] == '\r')) {
                        line_buf[--len] = '\0';
                    }
                    char *trimmed = tui_pad_or_trim(line_buf, cols - 4);
                    printf("\x1b[%d;1H\x1b[2K  \x1b[37m%s\x1b[0m", 3 + ln++, trimmed);
                    free(trimmed);
                    count_lines++;
                }
                if (count_lines == 0) {
                    printf("\x1b[%d;1H\x1b[2K\x1b[2m  (empty file)\x1b[0m", 3 + ln++);
                }
                fclose(f);
            }
        }

        tui_draw_bottom_bar(entry->name, "");
        tui_end_frame();

        int c = tui_read_byte();
        if (c < 0) {
            continue;
        }
        if (c == 0x1b) {
            int c2 = tui_read_byte_after_esc();
            if (c2 == '[') {
                tui_read_byte();
                continue;
            }
            return 0; /* back */
        }
        if (c == 3 || c == 'q') {
            return 0;
        }
        if (c == 'r' || c == 'R') {
            trash_restore(entry);
            return 1; /* modified */
        }
        if (c == 'x' || c == 'X') {
            TuiPopupResult r = tui_popup_input("DELETE FOREVER?", NULL, 0, NULL, 0, NULL, NULL);
            if (r.confirmed) {
                trash_delete_entry(entry);
                return 1; /* modified */
            }
            continue;
        }
        if ((c == 'o' || c == 'O') && entry->is_dir) {
            browse_dir_screen(path, entry->name);
            tui_clear_screen();
        }
    }
}

void trash_viewer_show(void) {
    size_t count = 0;
    TrashEntry *entries = trash_load_meta(&count);
    if (!entries || count == 0) {
        if (entries) {
            trash_free_meta(entries, count);
        }
        printf("\x1b[2m  (trash is empty)\x1b[0m\n");
        return;
    }

    tui_enter_alt();

    TrashSort current_sort = DEFAULT_TRASH_SORT;
    sort_trash_entries(entries, count, current_sort);

    IdSet selected = {0};
    size_t sel = 0;
    size_t scroll_top = 0;

    g_active_trash_ctx.entries_ptr = &entries;
    g_active_trash_ctx.count_ptr = &count;
    g_active_trash_ctx.sel_ptr = &sel;
    g_active_trash_ctx.scroll_top_ptr = &scroll_top;
    g_active_trash_ctx.selected_ptr = &selected;
    g_active_trash_ctx.sort_ptr = &current_sort;
    tui_set_resize_callback(on_trash_resize);
    tui_clear_screen();

    for (;;) {
        int v = vis_entries();
        if (sel < scroll_top) {
            scroll_top = sel;
        }
        if (sel >= scroll_top + (size_t)v) {
            scroll_top = sel - (size_t)v + 1;
        }

        render_screen(entries, count, sel, scroll_top, &selected, current_sort);

        int c = tui_read_byte();
        if (c < 0) {
            continue;
        }

        if (c == 0x1b) {
            int c2 = tui_read_byte_after_esc();
            if (c2 != '[') {
                if (selected.count > 0) {
                    idset_clear(&selected);
                    continue;
                }
                break;
            }
            int c3 = tui_read_byte();
            if (c3 == 'A') {
                if (sel > 0) {
                    sel--;
                }
            } else if (c3 == 'B') {
                if (sel + 1 < count) {
                    sel++;
                }
            }
            continue;
        }

        if (c == 3 || c == 'q') {
            if (selected.count > 0) {
                idset_clear(&selected);
                continue;
            }
            break;
        }

        if (c == ' ') {
            if (count > 0) {
                idset_toggle(&selected, entries[sel].id);
            }
            continue;
        }

        if (c == 'a' || c == 'A') {
            if (selected.count == count) {
                idset_clear(&selected);
            } else {
                idset_clear(&selected);
                for (size_t i = 0; i < count; i++) {
                    idset_toggle(&selected, entries[i].id);
                }
            }
            continue;
        }

        if (c == 's' || c == 'S') {
            SortPickResult res = sort_show_picker("trash", current_sort.key, current_sort.dir, tui_rows() - 2);
            if (res.picked) {
                const char *prev_id = (count > 0) ? entries[sel].id : NULL;
                char saved_id[768] = {0};
                if (prev_id) {
                    snprintf(saved_id, sizeof(saved_id), "%s", prev_id);
                }
                current_sort.key = (TrashSortKey)res.key;
                current_sort.dir = res.dir;
                sort_trash_entries(entries, count, current_sort);
                sel = 0;
                if (saved_id[0] != '\0') {
                    for (size_t i = 0; i < count; i++) {
                        if (strcmp(entries[i].id, saved_id) == 0) {
                            sel = i;
                            break;
                        }
                    }
                }
            }
            continue;
        }

        /* T-011: Restore */
        if (c == 'r' || c == 'R') {
            if (count == 0) {
                continue;
            }
            if (selected.count > 0) {
                for (size_t i = 0; i < count; i++) {
                    if (idset_has(&selected, entries[i].id)) {
                        trash_restore(&entries[i]);
                    }
                }
                idset_clear(&selected);
            } else {
                trash_restore(&entries[sel]);
            }

            trash_free_meta(entries, count);
            entries = trash_load_meta(&count);
            if (!entries || count == 0) {
                if (entries) trash_free_meta(entries, count);
                break;
            }
            sort_trash_entries(entries, count, current_sort);
            if (sel >= count) {
                sel = count - 1;
            }
            continue;
        }

        /* T-012: Delete Forever */
        if (c == 'x' || c == 'X') {
            if (count == 0) {
                continue;
            }
            char title[128];
            if (selected.count > 1) {
                snprintf(title, sizeof(title), "DELETE %zu ITEMS FOREVER?", selected.count);
            } else {
                snprintf(title, sizeof(title), "DELETE FOREVER?");
            }
            TuiPopupResult r = tui_popup_input(title, NULL, 0, NULL, 0, NULL, NULL);
            if (r.confirmed) {
                if (selected.count > 0) {
                    for (size_t i = 0; i < count; i++) {
                        if (idset_has(&selected, entries[i].id)) {
                            trash_delete_entry(&entries[i]);
                        }
                    }
                    idset_clear(&selected);
                } else {
                    trash_delete_entry(&entries[sel]);
                }

                trash_free_meta(entries, count);
                entries = trash_load_meta(&count);
                if (!entries || count == 0) {
                    if (entries) trash_free_meta(entries, count);
                    break;
                }
                sort_trash_entries(entries, count, current_sort);
                if (sel >= count) {
                    sel = count - 1;
                }
            }
            continue;
        }

        /* T-013: Empty Trash */
        if (c == 'd' || c == 'D') {
            const char *body[] = {"This cannot be undone."};
            TuiPopupResult r = tui_popup_input("EMPTY TRASH?", NULL, 0, body, 1, NULL, NULL);
            if (r.confirmed) {
                trash_delete_all();
                trash_free_meta(entries, count);
                break;
            }
            continue;
        }

        /* T-014: Preview */
        if (c == '\r' || c == '\n') {
            if (count > 0 && selected.count == 0) {
                int mod = show_preview_modal(&entries[sel]);
                if (mod) {
                    trash_free_meta(entries, count);
                    entries = trash_load_meta(&count);
                    if (!entries || count == 0) {
                        if (entries) trash_free_meta(entries, count);
                        break;
                    }
                    sort_trash_entries(entries, count, current_sort);
                    if (sel >= count) {
                        sel = count - 1;
                    }
                }
            }
            continue;
        }
    }

    tui_set_resize_callback(NULL);
    memset(&g_active_trash_ctx, 0, sizeof(g_active_trash_ctx));
    idset_free(&selected);
    tui_exit_alt();
}
