#ifndef FSH_FILEOPS_FILE_OPS_UNDO_H
#define FSH_FILEOPS_FILE_OPS_UNDO_H

#include "fileops/file_ops.h"

int file_ops_can_undo(const FileOp *op);
char *file_ops_perform_undo(const FileOp *op);

#endif
