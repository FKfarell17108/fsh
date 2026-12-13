#include "input/line_editor.h"

#include "bookmarks/bookmark_picker.h"
#include "completion/completion.h"
#include "completion/completion_picker.h"
#include "fileops/general_history_viewer.h"
#include "highlight/highlight.h"
#include "input/history.h"
#include "input/history_manager.h"
#include "platform/platform.h"
#include "search/search.h"
#include "tui/tui.h"

#include <ctype.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef struct {
    char *buf;
    size_t len;
    size_t capacity;
    size_t cursor;
} LineBuf;

static void linebuf_init(LineBuf *lb) {
    lb->capacity = 128;
    lb->buf = malloc(lb->capacity);
    lb->buf[0] = '\0';
    lb->len = 0;
    lb->cursor = 0;
}

static void linebuf_ensure(LineBuf *lb, size_t extra) {
    if (lb->len + extra + 1 <= lb->capacity) {
        return;
    }
    while (lb->len + extra + 1 > lb->capacity) {
        lb->capacity *= 2;
    }
    lb->buf = realloc(lb->buf, lb->capacity);
}

static void linebuf_insert(LineBuf *lb, char c) {
    linebuf_ensure(lb, 1);
    memmove(lb->buf + lb->cursor + 1, lb->buf + lb->cursor, lb->len - lb->cursor + 1);
    lb->buf[lb->cursor] = c;
    lb->cursor++;
    lb->len++;
}

static void linebuf_delete_before_cursor(LineBuf *lb) {
    if (lb->cursor == 0) {
        return;
    }
    memmove(lb->buf + lb->cursor - 1, lb->buf + lb->cursor, lb->len - lb->cursor + 1);
    lb->cursor--;
    lb->len--;
}

static void linebuf_delete_at_cursor(LineBuf *lb) {
    if (lb->cursor >= lb->len) {
        return;
    }
    memmove(lb->buf + lb->cursor, lb->buf + lb->cursor + 1, lb->len - lb->cursor);
    lb->len--;
}

static void linebuf_set(LineBuf *lb, const char *text) {
    size_t tlen = strlen(text);
    if (tlen > lb->len) {
        linebuf_ensure(lb, tlen - lb->len);
    }
    memcpy(lb->buf, text, tlen + 1);
    lb->len = tlen;
    lb->cursor = tlen;
}

static void redraw(const char *prompt, LineBuf *lb) {
    char *highlighted = highlight_render(lb->buf);
    printf("\r\x1b[K%s%s", prompt, highlighted);
    free(highlighted);
    size_t tail = lb->len - lb->cursor;
    if (tail > 0) {
        printf("\x1b[%zuD", tail);
    }
    fflush(stdout);
}

static char *read_line_non_tty(const char *prompt) {
    printf("%s", prompt);
    fflush(stdout);

    size_t cap = 0;
    char *line = NULL;
    ssize_t n = getline(&line, &cap, stdin);
    if (n < 0) {
        free(line);
        return NULL;
    }
    while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r')) {
        line[--n] = '\0';
    }
    return line;
}

static int is_blank_line(const char *s) {
    while (*s) {
        if (!isspace((unsigned char)*s)) {
            return 0;
        }
        s++;
    }
    return 1;
}

static void completion_replace_tail(LineBuf *lb, const char *partial, const char *replacement) {
    size_t plen = strlen(partial);
    size_t keep = lb->len >= plen ? lb->len - plen : 0;
    char newline[8192];
    snprintf(newline, sizeof(newline), "%.*s%s", (int)keep, lb->buf, replacement);
    linebuf_set(lb, newline);
}

static char g_initial_line[8192] = {0};
static int g_has_initial = 0;

void line_editor_set_initial(const char *initial) {
    if (initial) {
        snprintf(g_initial_line, sizeof(g_initial_line), "%s", initial);
        g_has_initial = 1;
    }
}

char *line_editor_read(const char *prompt) {
    if (!isatty(STDIN_FILENO)) {
        return read_line_non_tty(prompt);
    }

    platform_raw_mode_enable();

    LineBuf lb;
    linebuf_init(&lb);
    long history_pos = -1;
    char saved_line[4096] = {0};

    if (g_has_initial) {
        linebuf_set(&lb, g_initial_line);
        g_has_initial = 0;
        g_initial_line[0] = '\0';
        redraw(prompt, &lb);
    } else {
        printf("%s", prompt);
        fflush(stdout);
    }

    int eof = 0;

    for (;;) {
        char c;
        ssize_t n = read(STDIN_FILENO, &c, 1);
        if (n <= 0) {
            continue;
        }

        if (c == '\r' || c == '\n') {
            printf("\r\n");
            break;
        }

        if (c == 3) {
            printf("^C\r\n");
            linebuf_set(&lb, "");
            break;
        }

        if (c == 4) {
            if (lb.len == 0) {
                printf("\r\n");
                eof = 1;
                break;
            }
            continue;
        }

        if (c == 2) {
            BookmarkPickerResult br = bookmark_picker_show();
            if (br.selected) {
                if (chdir(br.path) != 0) {
                    /* best effort */
                }
            }
            redraw(prompt, &lb);
            continue;
        }

        if (c == 8) {
            general_history_viewer_show();
            redraw(prompt, &lb);
            continue;
        }

        if (c == 0x12) {
            SearchSessionResult sr = search_show();
            if (sr.has_result) {
                linebuf_set(&lb, sr.value);
            }
            redraw(prompt, &lb);
            continue;
        }

        if (c == '\t') {
            if (is_blank_line(lb.buf)) {
                if (history_count() == 0) {
                    printf("\r\n\x1b[2m  (no command history yet)\x1b[0m\r\n");
                    redraw(prompt, &lb);
                    continue;
                }
                HistoryManagerResult hr = history_manager_show();
                if (hr.selected) {
                    linebuf_set(&lb, hr.cmd);
                }
                redraw(prompt, &lb);
                continue;
            }

            CompletionResult cr = completion_get_candidates(lb.buf);
            if (cr.candidates.count == 0) {
                completion_free(&cr.candidates);
                continue;
            }
            if (cr.candidates.count == 1) {
                completion_replace_tail(&lb, cr.partial, cr.candidates.items[0]);
                completion_free(&cr.candidates);
                redraw(prompt, &lb);
                continue;
            }

            char *prefix = completion_common_prefix(&cr.candidates);
            if (strlen(prefix) > strlen(cr.partial)) {
                completion_replace_tail(&lb, cr.partial, prefix);
                free(prefix);
                completion_free(&cr.candidates);
                redraw(prompt, &lb);
                continue;
            }
            free(prefix);

            CompletionPickResult pr = completion_picker_show(&cr.candidates);
            if (pr.kind == COMPLETION_PICK_SELECTED) {
                completion_replace_tail(&lb, cr.partial, pr.chosen);
            } else if (pr.kind == COMPLETION_PICK_HISTORY) {
                HistoryManagerResult hr = history_manager_show();
                if (hr.selected) {
                    linebuf_set(&lb, hr.cmd);
                }
            }
            completion_free(&cr.candidates);
            redraw(prompt, &lb);
            continue;
        }

        if (c == 127) {
            linebuf_delete_before_cursor(&lb);
            redraw(prompt, &lb);
            continue;
        }

        if (c == 27) {
            char seq[2];
            int b0 = tui_read_byte_after_esc();
            if (b0 < 0) {
                continue;
            }
            seq[0] = (char)b0;
            if (read(STDIN_FILENO, &seq[1], 1) <= 0) {
                continue;
            }

            if (seq[0] == '[') {
                if (seq[1] == 'A') {
                    if (history_pos == -1 && history_count() > 0) {
                        strncpy(saved_line, lb.buf, sizeof(saved_line) - 1);
                    }
                    long next = history_pos + 1;
                    if ((size_t)next < history_count()) {
                        history_pos = next;
                        linebuf_set(&lb, history_get((size_t)history_pos));
                    }
                } else if (seq[1] == 'B') {
                    if (history_pos > 0) {
                        history_pos--;
                        linebuf_set(&lb, history_get((size_t)history_pos));
                    } else if (history_pos == 0) {
                        history_pos = -1;
                        linebuf_set(&lb, saved_line);
                    }
                } else if (seq[1] == 'C') {
                    if (lb.cursor < lb.len) {
                        lb.cursor++;
                        printf("\x1b[C");
                        fflush(stdout);
                    }
                    continue;
                } else if (seq[1] == 'D') {
                    if (lb.cursor > 0) {
                        lb.cursor--;
                        printf("\x1b[D");
                        fflush(stdout);
                    }
                    continue;
                } else if (seq[1] == 'H') {
                    if (lb.cursor > 0) {
                        printf("\x1b[%zuD", lb.cursor);
                        fflush(stdout);
                        lb.cursor = 0;
                    }
                    continue;
                } else if (seq[1] == 'F') {
                    if (lb.cursor < lb.len) {
                        printf("\x1b[%zuC", lb.len - lb.cursor);
                        fflush(stdout);
                        lb.cursor = lb.len;
                    }
                    continue;
                } else if (seq[1] == '3') {
                    char tilde;
                    if (read(STDIN_FILENO, &tilde, 1) > 0) {
                        linebuf_delete_at_cursor(&lb);
                    }
                }
                redraw(prompt, &lb);
            }
            continue;
        }

        if ((unsigned char)c < 32) {
            continue;
        }

        linebuf_insert(&lb, c);
        redraw(prompt, &lb);
    }

    platform_raw_mode_disable();

    if (eof) {
        free(lb.buf);
        return NULL;
    }

    char *result = strdup(lb.buf);
    free(lb.buf);
    return result;
}
