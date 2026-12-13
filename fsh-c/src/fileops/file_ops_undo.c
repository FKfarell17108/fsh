#include "fileops/file_ops_undo.h"

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void path_dirname(const char *path, char *out, size_t out_size) {
    const char *slash = strrchr(path, '/');
    if (!slash) {
        snprintf(out, out_size, ".");
        return;
    }
    if (slash == path) {
        snprintf(out, out_size, "/");
        return;
    }
    size_t len = (size_t)(slash - path);
    if (len >= out_size) {
        len = out_size - 1;
    }
    memcpy(out, path, len);
    out[len] = '\0';
}

int file_ops_can_undo(const FileOp *op) {
    if (!op || op->status != FILEOP_DONE) {
        return 0;
    }
    if (op->kind == FILEOP_COPY) {
        return access(op->dest_path, F_OK) == 0;
    }
    if (op->kind == FILEOP_MOVE || op->kind == FILEOP_CUT) {
        return (access(op->dest_path, F_OK) == 0) && (access(op->src_path, F_OK) != 0);
    }
    if (op->kind == FILEOP_RENAME) {
        char dir[4096];
        path_dirname(op->dest_path, dir, sizeof(dir));
        char undo_dest[4608];
        snprintf(undo_dest, sizeof(undo_dest), "%s/%s", dir, op->src_name);
        return (access(op->dest_path, F_OK) == 0) && (access(undo_dest, F_OK) != 0);
    }
    return 0;
}

char *file_ops_perform_undo(const FileOp *op) {
    if (!op) {
        return strdup("Invalid operation");
    }
    if (op->kind == FILEOP_COPY) {
        if (file_ops_remove_recursive(op->dest_path) != 0) {
            return strdup(strerror(errno));
        }
        return NULL;
    }
    if (op->kind == FILEOP_MOVE || op->kind == FILEOP_CUT) {
        char src_dir[4096];
        path_dirname(op->src_path, src_dir, sizeof(src_dir));
        file_ops_mkdir_p(src_dir);
        if (rename(op->dest_path, op->src_path) == 0) {
            return NULL;
        }
        if (file_ops_copy_recursive(op->dest_path, op->src_path) == 0) {
            file_ops_remove_recursive(op->dest_path);
            return NULL;
        }
        return strdup(strerror(errno));
    }
    if (op->kind == FILEOP_RENAME) {
        char dir[4096];
        path_dirname(op->dest_path, dir, sizeof(dir));
        char undo_dest[4608];
        snprintf(undo_dest, sizeof(undo_dest), "%s/%s", dir, op->src_name);
        if (rename(op->dest_path, undo_dest) == 0) {
            return NULL;
        }
        return strdup(strerror(errno));
    }
    return strdup("Unsupported operation");
}
