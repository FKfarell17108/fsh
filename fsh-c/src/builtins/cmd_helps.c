#include "builtins/cmd_helps.h"

#include "platform/platform.h"
#include "tui/tui.h"
#include "util/strbuf.h"

#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef enum {
    HELP_KIND_SECTION,
    HELP_KIND_ITEM,
    HELP_KIND_DIVIDER
} HelpKind;

typedef struct {
    HelpKind kind;
    const char *title;
    const char *key;
    const char *desc;
} HelpEntry;

static const HelpEntry HELP_DATA[] = {
    { HELP_KIND_SECTION, "Shell Core", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "cmd1 | cmd2",          "pipe — stdout of cmd1 goes to stdin of cmd2" },
    { HELP_KIND_ITEM, NULL, "cmd > file",            "redirect stdout to file (overwrite)" },
    { HELP_KIND_ITEM, NULL, "cmd >> file",           "redirect stdout to file (append)" },
    { HELP_KIND_ITEM, NULL, "cmd < file",            "redirect stdin from file" },
    { HELP_KIND_ITEM, NULL, "cmd1 && cmd2",          "run cmd2 only if cmd1 succeeds (exit 0)" },
    { HELP_KIND_ITEM, NULL, "cmd1 || cmd2",          "run cmd2 only if cmd1 fails (non-zero exit)" },
    { HELP_KIND_ITEM, NULL, "cmd1 ; cmd2",           "run both commands sequentially regardless of exit code" },
    { HELP_KIND_ITEM, NULL, "cmd &",                 "run command in background (non-blocking)" },
    { HELP_KIND_ITEM, NULL, "$HOME  $USER  $PATH",   "environment variable expansion in any argument" },
    { HELP_KIND_ITEM, NULL, "vim / htop / ssh",      "full PTY support — interactive TUI apps work natively" },
    { HELP_KIND_ITEM, NULL, "\\$var  'no expand'",   "escape or single-quote to suppress variable expansion" },

    { HELP_KIND_SECTION, "Built-in Commands", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "ls",                    "interactive file browser — grid layout, preview, git status" },
    { HELP_KIND_ITEM, NULL, "dir",                   "interactive directory-only browser — same features as ls" },
    { HELP_KIND_ITEM, NULL, "cd [path]",             "change directory — supports ~, ~/path, and relative paths" },
    { HELP_KIND_ITEM, NULL, "clear / cls",           "clear screen and scrollback buffer" },
    { HELP_KIND_ITEM, NULL, "alias [name=value]",    "create, list, or show aliases; no args = list all" },
    { HELP_KIND_ITEM, NULL, "unalias <name>",        "remove a defined alias by name" },
    { HELP_KIND_ITEM, NULL, "history",               "open general activity log (commands + file ops + trash)" },
    { HELP_KIND_ITEM, NULL, "trash",                 "open trash manager — browse, preview, restore, delete" },
    { HELP_KIND_ITEM, NULL, "search",                "open fuzzy search (same as Ctrl+R from the prompt)" },
    { HELP_KIND_ITEM, NULL, "bookmarks",             "open bookmark picker to jump to a saved directory" },
    { HELP_KIND_ITEM, NULL, "fshrc init",            "generate a default ~/.fshrc configuration file" },
    { HELP_KIND_ITEM, NULL, "fshrc reload",          "hot-reload ~/.fshrc without restarting the shell" },
    { HELP_KIND_ITEM, NULL, "fshrc path",            "print the full path to the active config file" },
    { HELP_KIND_ITEM, NULL, "fshrc version",         "show the current fsh version from package.json" },
    { HELP_KIND_ITEM, NULL, "neofetch preview",      "display system info with the FSH ASCII logo" },
    { HELP_KIND_ITEM, NULL, "neofetch on / off",     "enable or disable neofetch display on every startup" },
    { HELP_KIND_ITEM, NULL, "fsh",                   "show FSH shell info: developer, version, and tips" },
    { HELP_KIND_ITEM, NULL, "source ~/.fshrc",       "re-source the fshrc file to apply config changes" },
    { HELP_KIND_ITEM, NULL, "echo / pwd / type",     "standard shell utilities built into fsh" },
    { HELP_KIND_ITEM, NULL, "helps",                 "open this keyboard shortcut reference screen" },
    { HELP_KIND_ITEM, NULL, "exit",                  "exit fsh and return to the parent shell or session" },

    { HELP_KIND_SECTION, "Prompt Shortcuts", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "Tab  (empty line)",     "open the visual command history picker" },
    { HELP_KIND_ITEM, NULL, "Tab  (with text)",      "auto-complete command, path, or alias inline" },
    { HELP_KIND_ITEM, NULL, "Tab  (multi-match)",    "show interactive completion picker when many candidates match" },
    { HELP_KIND_ITEM, NULL, "Ctrl+R",                "fuzzy search across history, files, dirs, builtins, executables" },
    { HELP_KIND_ITEM, NULL, "Ctrl+H",                "open general activity log (commands + file ops + trash)" },
    { HELP_KIND_ITEM, NULL, "Ctrl+B",                "open bookmark picker and cd to selected folder" },
    { HELP_KIND_ITEM, NULL, "Ctrl+C",                "cancel current input line and return a fresh prompt" },
    { HELP_KIND_ITEM, NULL, "↑ ↓  (at prompt)",      "navigate through command history inline" },

    { HELP_KIND_SECTION, "ls / dir — File & Directory Browser", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "↑ ↓ ← →",               "navigate the file grid" },
    { HELP_KIND_ITEM, NULL, "Home / End",            "jump to first or last item in the grid" },
    { HELP_KIND_ITEM, NULL, "Enter  (file)",         "open with editor picker (choose from installed editors)" },
    { HELP_KIND_ITEM, NULL, "Enter  (dir)",          "enter directory — stays in browser, no alt-screen exit" },
    { HELP_KIND_ITEM, NULL, "Enter  (image)",        "open image in feh window (auto-sized and centered)" },
    { HELP_KIND_ITEM, NULL, "Tab",                   "go to parent directory" },
    { HELP_KIND_ITEM, NULL, "Space",                 "toggle selection on item at cursor" },
    { HELP_KIND_ITEM, NULL, "A",                     "select all items / deselect all if all already selected" },
    { HELP_KIND_ITEM, NULL, "C",                     "copy selected item(s) to clipboard" },
    { HELP_KIND_ITEM, NULL, "X",                     "cut selected item(s) to clipboard" },
    { HELP_KIND_ITEM, NULL, "V",                     "paste clipboard contents into the current directory" },
    { HELP_KIND_ITEM, NULL, "R",                     "rename item at cursor with an inline text input" },
    { HELP_KIND_ITEM, NULL, "M",                     "move mode — navigate to destination, press Y to confirm" },
    { HELP_KIND_ITEM, NULL, "D",                     "move selected item(s) to trash (shows preview before confirming)" },
    { HELP_KIND_ITEM, NULL, "N",                     "create new folder with inline text input" },
    { HELP_KIND_ITEM, NULL, "T",                     "create new file with inline text input (ls only)" },
    { HELP_KIND_ITEM, NULL, "S",                     "open sort picker overlay" },
    { HELP_KIND_ITEM, NULL, "B",                     "toggle bookmark on directory at cursor (gold = bookmarked)" },
    { HELP_KIND_ITEM, NULL, "Ctrl+B",                "open bookmark picker and cd to selected folder" },
    { HELP_KIND_ITEM, NULL, "/",                     "open quick search — recursive fuzzy search through subdirectories" },
    { HELP_KIND_ITEM, NULL, "O  (on dir/preview)",   "enter browse mode — navigate inside the preview panel" },
    { HELP_KIND_ITEM, NULL, "O  (on image)",         "open image in feh window" },
    { HELP_KIND_ITEM, NULL, "O  (on text)",          "enter preview mode — full cursor navigation inside the file" },
    { HELP_KIND_ITEM, NULL, "P",                     "toggle between split preview and overlay preview mode" },
    { HELP_KIND_ITEM, NULL, ".",                     "toggle hidden files (dotfiles) on or off" },
    { HELP_KIND_ITEM, NULL, "PgUp / PgDn",           "scroll preview panel content up or down" },
    { HELP_KIND_ITEM, NULL, "H",                     "open file operations log (copy / move / rename history)" },
    { HELP_KIND_ITEM, NULL, "Esc  (clipboard)",       "cancel active clipboard without leaving the browser" },
    { HELP_KIND_ITEM, NULL, "Esc  (search)",          "clear search query and return to normal view" },
    { HELP_KIND_ITEM, NULL, "Esc  (selection)",       "deselect all selected items" },
    { HELP_KIND_ITEM, NULL, "Esc  (base)",            "quit the browser and return to the shell prompt" },

    { HELP_KIND_SECTION, "Preview Panel  (ls and dir)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "split mode",             "terminal ≥ 110 cols — preview occupies right 40% of screen" },
    { HELP_KIND_ITEM, NULL, "overlay mode",           "terminal < 110 cols — 12-line preview above the bottom bar" },
    { HELP_KIND_ITEM, NULL, "P",                      "manually toggle between split and overlay mode" },
    { HELP_KIND_ITEM, NULL, "PgUp / PgDn",           "scroll the preview panel body without leaving the grid" },
    { HELP_KIND_ITEM, NULL, "file preview",           "shows syntax-highlighted content with line numbers" },
    { HELP_KIND_ITEM, NULL, "file metadata",          "size, modified date, permissions, file type — sticky header" },
    { HELP_KIND_ITEM, NULL, "dir preview",            "shows item count, dirs/files breakdown, size, and sorted listing" },
    { HELP_KIND_ITEM, NULL, "image preview",          "shows dimensions, size, modified date, and type in the panel" },
    { HELP_KIND_ITEM, NULL, "video selection",        "shows a 'Video Not Supported' overlay popup instead of crashing" },
    { HELP_KIND_ITEM, NULL, "sticky headers",         "file and directory metadata headers remain visible when scrolling" },

    { HELP_KIND_SECTION, "Browse Mode  (O inside ls or dir)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "O",                      "enter browse mode — navigate preview panel with keyboard" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "move cursor through directory listing in the preview panel" },
    { HELP_KIND_ITEM, NULL, "PgUp / PgDn",           "fast scroll 5 lines up or down in browse mode" },
    { HELP_KIND_ITEM, NULL, "Enter  (on dir)",        "drill into subdirectory without leaving the main browser" },
    { HELP_KIND_ITEM, NULL, "Enter  (on file)",       "open the file with the editor picker" },
    { HELP_KIND_ITEM, NULL, "Enter  (on image)",      "open image in feh window" },
    { HELP_KIND_ITEM, NULL, "Space",                  "cd into the directory currently shown in the preview panel" },
    { HELP_KIND_ITEM, NULL, "Tab",                    "go up one level in the preview panel directory" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "exit browse mode and return to normal grid navigation" },

    { HELP_KIND_SECTION, "Preview Mode  (O on a text file)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "O  (on text file)",      "enter full preview mode with editor-like cursor navigation" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "move cursor row by row through file content" },
    { HELP_KIND_ITEM, NULL, "← →",                   "move cursor column by column with horizontal scrolling" },
    { HELP_KIND_ITEM, NULL, "wrap + edge scroll",     "cursor wraps to next/prev line at line boundaries" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "exit preview mode and return to grid navigation" },

    { HELP_KIND_SECTION, "Quick Search  (/ inside ls or dir)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "/",                      "open search mode — bottom bar becomes a live search input" },
    { HELP_KIND_ITEM, NULL, "type to filter",         "fuzzy match across all subdirectories in real time (depth 4)" },
    { HELP_KIND_ITEM, NULL, "↑ ↓ ← →",               "navigate filtered results while search mode is active" },
    { HELP_KIND_ITEM, NULL, "Enter",                  "confirm — close search bar while keeping filter active" },
    { HELP_KIND_ITEM, NULL, "Enter  (on dir)",        "navigate into the matched directory and clear the search" },
    { HELP_KIND_ITEM, NULL, "Enter  (on file)",       "open the matched file with the editor picker" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "clear the search query and return to normal view" },
    { HELP_KIND_ITEM, NULL, "result paths",           "results show relative path from current dir (e.g. src/main.ts)" },
    { HELP_KIND_ITEM, NULL, "max 200 results",        "capped at 200 results to keep performance fast" },
    { HELP_KIND_ITEM, NULL, "auto-skipped dirs",      "node_modules · .git · dist · build · .next · __pycache__" },

    { HELP_KIND_SECTION, "Clipboard & Multi-Select", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "Space",                  "toggle selection on the item at cursor" },
    { HELP_KIND_ITEM, NULL, "A",                      "select all / deselect all" },
    { HELP_KIND_ITEM, NULL, "C  (multi-select)",      "copy all selected items into a single clipboard operation" },
    { HELP_KIND_ITEM, NULL, "X  (multi-select)",      "cut all selected items into a single clipboard operation" },
    { HELP_KIND_ITEM, NULL, "V",                      "paste all clipboard items into current directory sequentially" },
    { HELP_KIND_ITEM, NULL, "clipboard indicator",    "bottom bar shows item count when multiple items are selected" },
    { HELP_KIND_ITEM, NULL, "error report",           "after paste, error count is reported; successful items still land" },
    { HELP_KIND_ITEM, NULL, "persistent clipboard",   "clipboard stays active across folder navigation (copy → navigate → paste)" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "cancel clipboard without quitting; selection cleared separately" },

    { HELP_KIND_SECTION, "Sort Options  (S)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "S  in ls / dir",         "open sort picker overlay for the file grid" },
    { HELP_KIND_ITEM, NULL, "Name A→Z / Z→A",         "sort alphabetically ascending or descending" },
    { HELP_KIND_ITEM, NULL, "Type",                   "dirs first then files, alphabetically within each group" },
    { HELP_KIND_ITEM, NULL, "Size large / small",     "sort by file or folder size descending or ascending" },
    { HELP_KIND_ITEM, NULL, "Date newest / oldest",   "sort by modification time newest-first or oldest-first" },
    { HELP_KIND_ITEM, NULL, "Hidden last",            "push dotfiles to the bottom, all others sorted alphabetically" },
    { HELP_KIND_ITEM, NULL, "S  in trash",            "sort trash entries by date, name, size, or type" },
    { HELP_KIND_ITEM, NULL, "S  in file ops log",     "sort log entries by date, kind, or status" },

    { HELP_KIND_SECTION, "Inline File & Folder Creation", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "N  in ls / dir",         "create new folder — type name and press Enter to confirm" },
    { HELP_KIND_ITEM, NULL, "T  in ls",               "create new file — type name and press Enter to confirm" },
    { HELP_KIND_ITEM, NULL, "Esc  (in input)",        "cancel creation without creating anything" },
    { HELP_KIND_ITEM, NULL, "auto-jump",              "cursor automatically moves to the newly created item" },
    { HELP_KIND_ITEM, NULL, "duplicate check",        "creation is blocked if a file or folder with that name exists" },

    { HELP_KIND_SECTION, "Git Status in Browser", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "bottom bar indicator",   "shows git repo name and branch for the folder under the cursor" },
    { HELP_KIND_ITEM, NULL, "git: repo (branch)",     "green — folder is inside a git repository" },
    { HELP_KIND_ITEM, NULL, "no git",                 "red — folder has no git history" },
    { HELP_KIND_ITEM, NULL, "main / master branch",   "branch shown in gold color for main/master" },
    { HELP_KIND_ITEM, NULL, "dev / develop branch",   "branch shown in cyan color for dev/develop" },
    { HELP_KIND_ITEM, NULL, "~  yellow",              "modified file — has unstaged changes" },
    { HELP_KIND_ITEM, NULL, "+  green",               "staged or added — ready to commit" },
    { HELP_KIND_ITEM, NULL, "?  orange",              "untracked — not yet added to git" },
    { HELP_KIND_ITEM, NULL, "-  red",                 "deleted — removed from working tree" },
    { HELP_KIND_ITEM, NULL, "→  blue",                "renamed — file was moved or renamed" },
    { HELP_KIND_ITEM, NULL, "!  bright red",          "merge conflict — requires manual resolution" },

    { HELP_KIND_SECTION, "Bookmarks  (bookmarks / Ctrl+B)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "B  in ls / dir",         "toggle bookmark on directory at cursor" },
    { HELP_KIND_ITEM, NULL, "gold color",             "bookmarked directory shown in gold in the grid" },
    { HELP_KIND_ITEM, NULL, "Ctrl+B",                 "open bookmark picker from the prompt or inside ls/dir" },
    { HELP_KIND_ITEM, NULL, "bookmarks command",      "same as Ctrl+B — open picker from the shell prompt" },
    { HELP_KIND_ITEM, NULL, "Enter  in picker",       "cd to the bookmarked folder" },
    { HELP_KIND_ITEM, NULL, "X  in picker",           "remove bookmark from the list" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "cancel picker without navigating" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_bookmarks.json",  "bookmarks persist here across sessions" },

    { HELP_KIND_SECTION, "File Operations Log  (H inside ls/dir)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "H  in ls / dir",         "open the file operations log panel" },
    { HELP_KIND_ITEM, NULL, "Ctrl+H",                 "open general activity log from the shell prompt" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "navigate log entries" },
    { HELP_KIND_ITEM, NULL, "Space",                  "select / deselect entry" },
    { HELP_KIND_ITEM, NULL, "A",                      "select all / deselect all entries" },
    { HELP_KIND_ITEM, NULL, "Enter",                  "view full detail of the selected operation" },
    { HELP_KIND_ITEM, NULL, "U",                      "undo — reverse the operation (move back / rename back / remove copy)" },
    { HELP_KIND_ITEM, NULL, "X",                      "delete selected log entries (files are not affected)" },
    { HELP_KIND_ITEM, NULL, "S",                      "change sort order of log entries" },
    { HELP_KIND_ITEM, NULL, "undo indicator ↩",       "shown next to entries that can still be undone" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "go back to the file browser" },

    { HELP_KIND_SECTION, "Undo File Operations  (U in log)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "copy → undo",            "permanently delete the copy at the destination path" },
    { HELP_KIND_ITEM, NULL, "move → undo",            "move the item back to its original location" },
    { HELP_KIND_ITEM, NULL, "cut → undo",             "move the item back to its original location" },
    { HELP_KIND_ITEM, NULL, "rename → undo",          "rename the item back to its original name" },
    { HELP_KIND_ITEM, NULL, "↩ indicator",            "visible only when undo is still possible" },
    { HELP_KIND_ITEM, NULL, "undo not available",     "shown if files were moved or deleted since the operation" },

    { HELP_KIND_SECTION, "Trash Manager  (trash)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "navigate trash entries" },
    { HELP_KIND_ITEM, NULL, "Space",                  "select / deselect item" },
    { HELP_KIND_ITEM, NULL, "A",                      "select all / deselect all for bulk operations" },
    { HELP_KIND_ITEM, NULL, "Enter",                  "preview file or directory contents" },
    { HELP_KIND_ITEM, NULL, "O  (in preview)",        "browse directory listing of a trashed folder" },
    { HELP_KIND_ITEM, NULL, "R",                      "restore item to its original location" },
    { HELP_KIND_ITEM, NULL, "X",                      "delete item forever with confirmation dialog" },
    { HELP_KIND_ITEM, NULL, "D",                      "empty entire trash with confirmation dialog" },
    { HELP_KIND_ITEM, NULL, "S",                      "change sort order (date / name / size / type)" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "deselect all / quit trash manager" },
    { HELP_KIND_ITEM, NULL, "restore conflict",       "if original path is taken, restores as filename(restored)" },

    { HELP_KIND_SECTION, "Activity Log  (history / Ctrl+H)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "history command",        "open the general activity log from the prompt" },
    { HELP_KIND_ITEM, NULL, "Ctrl+H",                 "same as history command — open from the prompt" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "navigate category headers and entries" },
    { HELP_KIND_ITEM, NULL, "Enter  on category",     "open category editor (Commands / File Mutations / Trash Ops)" },
    { HELP_KIND_ITEM, NULL, "Enter  on entry",        "view full detail of the selected event" },
    { HELP_KIND_ITEM, NULL, "Enter  (show more)",     "expand category to show all entries beyond preview" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "go back to the main shell prompt" },

    { HELP_KIND_SECTION, "Activity Log — Category Editor", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "Enter on category",      "open the dedicated editor for that category" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "navigate entries within the category" },
    { HELP_KIND_ITEM, NULL, "Space",                  "select / deselect entry" },
    { HELP_KIND_ITEM, NULL, "A",                      "select all / deselect all" },
    { HELP_KIND_ITEM, NULL, "Enter  (Commands)",      "paste command to the prompt and execute it immediately" },
    { HELP_KIND_ITEM, NULL, "Enter  (other)",         "open detail view for the selected entry" },
    { HELP_KIND_ITEM, NULL, "X",                      "delete selected entries (with confirmation)" },
    { HELP_KIND_ITEM, NULL, "D",                      "delete all entries in the category at once" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "return to main activity log without losing scroll position" },

    { HELP_KIND_SECTION, "Fuzzy Search  (search / Ctrl+R)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "Ctrl+R / search",        "open full-screen fuzzy search from the prompt" },
    { HELP_KIND_ITEM, NULL, "type to filter",         "searches all sources simultaneously in real time" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "navigate results (skips category headers automatically)" },
    { HELP_KIND_ITEM, NULL, "Enter  (command)",       "paste command / builtin / alias / executable to the prompt" },
    { HELP_KIND_ITEM, NULL, "Enter  (directory)",     "open directory action panel — cd into or delete" },
    { HELP_KIND_ITEM, NULL, "Enter  (file)",          "open file preview with scrollable content" },
    { HELP_KIND_ITEM, NULL, "↑ ↓ / PgUp/PgDn",        "scroll file content in the file preview panel" },
    { HELP_KIND_ITEM, NULL, "Enter  (file preview)",  "open editor picker to open the file in an editor" },
    { HELP_KIND_ITEM, NULL, "← →  (editor)",         "navigate editor choices in the picker row" },
    { HELP_KIND_ITEM, NULL, "D  (in detail view)",    "move file or directory to trash with confirmation" },
    { HELP_KIND_ITEM, NULL, "Esc  (detail view)",     "return to search results from detail or preview" },
    { HELP_KIND_ITEM, NULL, "Esc  (search)",          "cancel search and return to the shell prompt" },
    { HELP_KIND_ITEM, NULL, "sources searched",       "history · files · directories · builtins · aliases · executables" },

    { HELP_KIND_SECTION, "Command History Picker  (Tab on empty line)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "Tab  (empty prompt)",    "open visual history picker grouped by time" },
    { HELP_KIND_ITEM, NULL, "Last hour / Today etc",  "groups: Last hour, Today, Yesterday, This week, Older" },
    { HELP_KIND_ITEM, NULL, "↑ ↓",                   "navigate entries and group headers" },
    { HELP_KIND_ITEM, NULL, "Space",                  "select / deselect entry for bulk delete" },
    { HELP_KIND_ITEM, NULL, "A",                      "select all / deselect all entries" },
    { HELP_KIND_ITEM, NULL, "Enter",                  "use command — paste and execute immediately" },
    { HELP_KIND_ITEM, NULL, "X / Delete",             "delete selected entries or entire group at cursor" },
    { HELP_KIND_ITEM, NULL, "D",                      "delete all history with confirmation" },
    { HELP_KIND_ITEM, NULL, "Esc",                    "deselect all / close history picker" },

    { HELP_KIND_SECTION, "Tab Completion", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "Tab  (single match)",    "auto-complete inline — no picker shown" },
    { HELP_KIND_ITEM, NULL, "Tab  (common prefix)",   "extend input to the longest shared prefix" },
    { HELP_KIND_ITEM, NULL, "Tab  (multi-match)",     "open interactive picker with all candidates" },
    { HELP_KIND_ITEM, NULL, "completion sources",     "commands, file paths, aliases, fshrc subcommands" },
    { HELP_KIND_ITEM, NULL, "source ~/.fshrc",        "Tab after 'source' suggests ~/.fshrc specifically" },
    { HELP_KIND_ITEM, NULL, "fshrc / neofetch",       "Tab after these shows their valid subcommands" },
    { HELP_KIND_ITEM, NULL, "Tab  (in picker)",       "switch from completion picker to history picker" },

    { HELP_KIND_SECTION, "Git Prompt Indicators", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "●  green",               "staged changes — added with git add" },
    { HELP_KIND_ITEM, NULL, "✚  yellow",              "modified files — changes not yet staged" },
    { HELP_KIND_ITEM, NULL, "…  red",                 "untracked files — not in the index" },
    { HELP_KIND_ITEM, NULL, "↑N  cyan",               "N commits ahead of the remote branch" },
    { HELP_KIND_ITEM, NULL, "↓N  red",                "N commits behind the remote branch" },
    { HELP_KIND_ITEM, NULL, "prompt format",          "fsh/foldername (branch ●↑2) >" },

    { HELP_KIND_SECTION, "Syntax Highlight Colors", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "bright green",           "valid builtin command (ls, cd, clear, history…)" },
    { HELP_KIND_ITEM, NULL, "light green",            "defined alias" },
    { HELP_KIND_ITEM, NULL, "red",                    "invalid or unknown command — not found in PATH" },
    { HELP_KIND_ITEM, NULL, "purple",                 "editor commands (vim, nvim, nano, code, hx…)" },
    { HELP_KIND_ITEM, NULL, "orange",                 "git tools (git, gh, hub)" },
    { HELP_KIND_ITEM, NULL, "teal",                   "node/npm tools (node, npm, npx, yarn, bun…)" },
    { HELP_KIND_ITEM, NULL, "gold",                   "python tools (python, pip, poetry…)" },
    { HELP_KIND_ITEM, NULL, "red-pink",               "system/sudo commands (sudo, kill, apt, systemctl…)" },
    { HELP_KIND_ITEM, NULL, "light blue",             "network tools (curl, wget, ssh, ping…)" },
    { HELP_KIND_ITEM, NULL, "light green",            "file ops (cp, mv, rm, grep, find, tar…)" },
    { HELP_KIND_ITEM, NULL, "sky blue",               "docker/k8s (docker, kubectl, helm…)" },
    { HELP_KIND_ITEM, NULL, "yellow",                 "build tools (make, tsc, cargo, gcc…)" },
    { HELP_KIND_ITEM, NULL, "blue-grey",              "shell utils (bash, env, which, man…)" },
    { HELP_KIND_ITEM, NULL, "semantic subcommands",   "git add → green · git reset → red · npm run → green" },
    { HELP_KIND_ITEM, NULL, "flags  (-v --help)",     "yellow / light blue depending on flag name" },
    { HELP_KIND_ITEM, NULL, "destructive flags",      "--force --delete --purge → red" },
    { HELP_KIND_ITEM, NULL, "cyan",                   "pipe and logical operators  (|  &&  ||)" },
    { HELP_KIND_ITEM, NULL, "orange",                 "redirects  (>  >>  <)" },
    { HELP_KIND_ITEM, NULL, "orange-gold",            "double-quoted strings  (\"hello\")" },
    { HELP_KIND_ITEM, NULL, "light green",            "single-quoted strings  ('hello')" },
    { HELP_KIND_ITEM, NULL, "amber",                  "incomplete / unterminated strings" },
    { HELP_KIND_ITEM, NULL, "magenta",                "environment variables  ($HOME  $USER  $PATH)" },
    { HELP_KIND_ITEM, NULL, "orange",                 "numeric arguments  (5, 1234, 3.14)" },
    { HELP_KIND_ITEM, NULL, "blue / white / dim-red", "path arguments — colored by whether path exists and type" },

    { HELP_KIND_SECTION, "Image Preview  (feh)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "supported formats",      "png · jpg · jpeg · gif · bmp · webp · ico · tiff · tif" },
    { HELP_KIND_ITEM, NULL, "Enter  on image",        "open image in auto-sized feh window" },
    { HELP_KIND_ITEM, NULL, "O  on image",            "same as Enter — open in feh" },
    { HELP_KIND_ITEM, NULL, "auto-sizing",            "fsh reads raw dimensions from binary headers to size the window" },
    { HELP_KIND_ITEM, NULL, "auto-centering",         "feh window is centered on screen automatically" },
    { HELP_KIND_ITEM, NULL, "auto-close",             "feh window closes when you navigate away or exit the browser" },
    { HELP_KIND_ITEM, NULL, "Esc  with feh open",     "close feh preview without leaving the browser" },
    { HELP_KIND_ITEM, NULL, "shell exit cleanup",     "feh is killed on shell exit or Ctrl+C to avoid orphan processes" },

    { HELP_KIND_SECTION, "Startup Behavior", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "fresh terminal",         "fsh shows neofetch with custom ASCII logo (if enabled)" },
    { HELP_KIND_ITEM, NULL, "launched from shell",    "fsh shows a clean professional banner instead of neofetch" },
    { HELP_KIND_ITEM, NULL, "neofetch on / off",      "toggle neofetch at startup with: neofetch on / neofetch off" },
    { HELP_KIND_ITEM, NULL, "neofetch preview",       "preview without changing startup setting" },
    { HELP_KIND_ITEM, NULL, "neofetch content",       "OS, kernel, shell version, CPU, RAM, disk, uptime, IP, palette" },

    { HELP_KIND_SECTION, "Config File  (~/.fshrc)", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "alias ll='ls -la'",      "define a shell alias" },
    { HELP_KIND_ITEM, NULL, "export EDITOR=nano",     "set an environment variable for the session" },
    { HELP_KIND_ITEM, NULL, "# comment",              "lines starting with # are ignored" },
    { HELP_KIND_ITEM, NULL, "fshrc reload",           "hot-reload config without restarting — all modules refresh" },
    { HELP_KIND_ITEM, NULL, "fshrc init",             "generate a default config with common aliases and exports" },
    { HELP_KIND_ITEM, NULL, "source ~/.fshrc",        "alternative way to reload — Tab completion suggests it" },

    { HELP_KIND_SECTION, "Data Files", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "~/.fsh_history",               "command history — max 500 unique commands" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_general_history.json",  "all activity log — commands, file ops, trash — max 500 events" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_fileops.json",          "file operations log — copy, move, rename — max 200 entries" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_trash/",                "trashed files storage directory" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_trash/.meta.json",      "trash metadata — original paths and timestamps" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_bookmarks.json",        "saved bookmark directories" },
    { HELP_KIND_ITEM, NULL, "~/.fshrc",                     "shell config — aliases and environment variables" },
    { HELP_KIND_ITEM, NULL, "~/.fsh_neofetch",              "neofetch on/off startup state" },

    { HELP_KIND_SECTION, "TUI Layout", NULL, NULL },
    { HELP_KIND_ITEM, NULL, "navbar  (row 1-2)",      "adaptive keyboard shortcut bar — collapses on narrow terminals" },
    { HELP_KIND_ITEM, NULL, "separator",              "dim horizontal line below the navbar" },
    { HELP_KIND_ITEM, NULL, "content area",           "main file grid or list — occupies all available rows" },
    { HELP_KIND_ITEM, NULL, "minibar  (row R-1)",     "quick-access hints: N New · T File · S Sort · B Bookmark · / Search" },
    { HELP_KIND_ITEM, NULL, "bottom bar  (row R)",    "path · counts · git status · clipboard state · scroll indicator" },
    { HELP_KIND_ITEM, NULL, "1-row navbar",           "used when 7 or fewer shortcuts fit on one line" },
    { HELP_KIND_ITEM, NULL, "2-row navbar",           "used when shortcuts overflow a single row" },
    { HELP_KIND_ITEM, NULL, "responsive layout",      "all screens recalculate on terminal resize — even while active" }
};

static const size_t TOTAL_HELP_ENTRIES = sizeof(HELP_DATA) / sizeof(HELP_DATA[0]);

static size_t count_shortcuts(void) {
    size_t count = 0;
    for (size_t i = 0; i < TOTAL_HELP_ENTRIES; i++) {
        if (HELP_DATA[i].kind == HELP_KIND_ITEM) {
            count++;
        }
    }
    return count;
}

static int vis_rows(void) {
    int r = tui_rows() - 4;
    return r > 1 ? r : 1;
}

static void adjust_scroll(size_t *sel, size_t *scroll_top) {
    int v = vis_rows();
    if (*sel < *scroll_top) {
        *scroll_top = *sel;
    }
    if (*sel >= *scroll_top + (size_t)v) {
        *scroll_top = *sel - (size_t)v + 1;
    }
}

static void draw_content(size_t sel, size_t scroll_top) {
    int start = 4;
    int cols = tui_cols();
    int v = vis_rows();
    int kw = cols * 36 / 100;
    if (kw > 34) kw = 34;
    if (kw < 12) kw = 12;

    StrBuf sb;
    strbuf_init(&sb);

    for (int i = 0; i < v; i++) {
        size_t idx = scroll_top + (size_t)i;
        char pos[32];
        snprintf(pos, sizeof(pos), "\x1b[%d;1H\x1b[2K\x1b[0m", start + i);
        strbuf_push_str(&sb, pos);

        if (idx >= TOTAL_HELP_ENTRIES) {
            continue;
        }

        const HelpEntry *entry = &HELP_DATA[idx];
        int is_active = (idx == sel);

        if (entry->kind == HELP_KIND_SECTION) {
            char title_upper[128];
            snprintf(title_upper, sizeof(title_upper), "  %s", entry->title ? entry->title : "");
            for (char *p = title_upper; *p; p++) {
                if (*p >= 'a' && *p <= 'z') *p = (char)(*p - 'a' + 'A');
            }
            if (is_active) {
                char *padded = tui_pad_or_trim(title_upper, cols);
                strbuf_push_str(&sb, "\x1b[47;30;1m");
                strbuf_push_str(&sb, padded);
                strbuf_push_str(&sb, "\x1b[0m");
                free(padded);
            } else {
                strbuf_push_str(&sb, "\x1b[36;1m");
                strbuf_push_str(&sb, title_upper);
                strbuf_push_str(&sb, " \x1b[2m");
                int tlen = (int)strlen(title_upper);
                int dash_count = cols - tlen - 2;
                for (int d = 0; d < dash_count; d++) {
                    strbuf_push_str(&sb, "\xe2\x94\x80");
                }
                strbuf_push_str(&sb, "\x1b[0m");
            }
        } else if (entry->kind == HELP_KIND_DIVIDER) {
            strbuf_push_str(&sb, "\x1b[2m  ");
            int dash_count = cols - 4;
            for (int d = 0; d < dash_count; d++) {
                strbuf_push_str(&sb, "\xe2\x94\x80");
            }
            strbuf_push_str(&sb, "\x1b[0m");
        } else {
            const char *key_str = entry->key ? entry->key : "";
            const char *desc_str = entry->desc ? entry->desc : "";

            char key_buf[64];
            size_t klen = strlen(key_str);
            if ((int)klen > kw - 2) {
                int copy_len = kw - 3;
                if (copy_len < 0) copy_len = 0;
                snprintf(key_buf, sizeof(key_buf), "%.*s…", copy_len, key_str);
            } else {
                snprintf(key_buf, sizeof(key_buf), "%s", key_str);
            }

            char key_padded[64];
            int current_klen = (int)tui_visible_len(key_buf);
            int pad_spaces = kw - current_klen;
            if (pad_spaces < 0) pad_spaces = 0;
            snprintf(key_padded, sizeof(key_padded), "%s%*s", key_buf, pad_spaces, "");

            int desc_max_w = cols - kw - 5;
            if (desc_max_w < 0) desc_max_w = 0;
            char desc_buf[256];
            size_t dlen = strlen(desc_str);
            if ((int)dlen > desc_max_w) {
                int copy_len = desc_max_w - 1;
                if (copy_len < 0) copy_len = 0;
                snprintf(desc_buf, sizeof(desc_buf), "%.*s…", copy_len, desc_str);
            } else {
                snprintf(desc_buf, sizeof(desc_buf), "%s", desc_str);
            }

            if (is_active) {
                char row_line[512];
                snprintf(row_line, sizeof(row_line), "  %s  %s", key_padded, desc_buf);
                char *padded = tui_pad_or_trim(row_line, cols);
                strbuf_push_str(&sb, "\x1b[47;30;1m");
                strbuf_push_str(&sb, padded);
                strbuf_push_str(&sb, "\x1b[0m");
                free(padded);
            } else {
                strbuf_push_str(&sb, "  \x1b[38;2;255;213;128m");
                strbuf_push_str(&sb, key_padded);
                strbuf_push_str(&sb, "\x1b[0m  \x1b[37m");
                strbuf_push_str(&sb, desc_buf);
                strbuf_push_str(&sb, "\x1b[0m");
            }
        }
    }

    fputs(sb.data, stdout);
    fflush(stdout);
    strbuf_free(&sb);
}

static void full_draw(size_t sel, size_t scroll_top) {
    NavRows nr;
    navrows_init(&nr);
    size_t r0 = navrows_add_row(&nr);
    navrows_add_item(&nr, r0, "↑↓ / jk", "Scroll", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "PgUp/PgDn", "Fast scroll", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "g / G", "Top / Bottom", NAV_DEFAULT);
    navrows_add_item(&nr, r0, "Esc", "Close", NAV_DEFAULT);
    tui_draw_navbar(&nr);
    navrows_free(&nr);

    draw_content(sel, scroll_top);

    char left[64];
    snprintf(left, sizeof(left), "FSH Help  %zu shortcuts", count_shortcuts());
    char right[64] = "";
    int v = vis_rows();
    if (TOTAL_HELP_ENTRIES > (size_t)v) {
        if (scroll_top + (size_t)v < TOTAL_HELP_ENTRIES) {
            snprintf(right, sizeof(right), "↓ %zu more", TOTAL_HELP_ENTRIES - (scroll_top + (size_t)v));
        } else {
            snprintf(right, sizeof(right), "end");
        }
    }
    tui_draw_bottom_bar(left, right);
}

static struct {
    size_t *sel;
    size_t *scroll_top;
} g_active_helps_ctx;

static void on_helps_resize(void) {
    if (g_active_helps_ctx.sel && g_active_helps_ctx.scroll_top) {
        tui_clear_screen();
        adjust_scroll(g_active_helps_ctx.sel, g_active_helps_ctx.scroll_top);
        full_draw(*g_active_helps_ctx.sel, *g_active_helps_ctx.scroll_top);
    }
}

int cmd_helps(int argc, char **args, int *exit_code) {
    (void)argc;
    (void)args;
    *exit_code = 0;

    if (!isatty(STDIN_FILENO) || !isatty(STDOUT_FILENO)) {
        return 1;
    }

    size_t sel = 0;
    size_t scroll_top = 0;

    g_active_helps_ctx.sel = &sel;
    g_active_helps_ctx.scroll_top = &scroll_top;
    tui_set_resize_callback(on_helps_resize);

    platform_raw_mode_enable();
    tui_enter_alt();
    tui_clear_screen();
    full_draw(sel, scroll_top);

    for (;;) {
        int b = tui_read_byte();
        if (b < 0) continue;

        if (b == '\x1b') {
            int seq = tui_read_byte_after_esc();
            if (seq < 0) {
                break;
            }
            if (seq == '[') {
                int c = tui_read_byte();
                if (c == 'A') {
                    if (sel > 0) sel--;
                    adjust_scroll(&sel, &scroll_top);
                    full_draw(sel, scroll_top);
                } else if (c == 'B') {
                    if (sel + 1 < TOTAL_HELP_ENTRIES) sel++;
                    adjust_scroll(&sel, &scroll_top);
                    full_draw(sel, scroll_top);
                } else if (c == 'H') {
                    sel = 0;
                    adjust_scroll(&sel, &scroll_top);
                    full_draw(sel, scroll_top);
                } else if (c == 'F') {
                    if (TOTAL_HELP_ENTRIES > 0) sel = TOTAL_HELP_ENTRIES - 1;
                    adjust_scroll(&sel, &scroll_top);
                    full_draw(sel, scroll_top);
                } else if (c == '5') {
                    int tilde = tui_read_byte();
                    if (tilde == '~') {
                        int v = vis_rows();
                        if (sel >= (size_t)v) sel -= (size_t)v;
                        else sel = 0;
                        adjust_scroll(&sel, &scroll_top);
                        full_draw(sel, scroll_top);
                    }
                } else if (c == '6') {
                    int tilde = tui_read_byte();
                    if (tilde == '~') {
                        int v = vis_rows();
                        sel += (size_t)v;
                        if (sel >= TOTAL_HELP_ENTRIES) {
                            sel = TOTAL_HELP_ENTRIES ? TOTAL_HELP_ENTRIES - 1 : 0;
                        }
                        adjust_scroll(&sel, &scroll_top);
                        full_draw(sel, scroll_top);
                    }
                }
            }
            continue;
        }

        if (b == 'q' || b == '\x03') {
            break;
        }
        if (b == 'k') {
            if (sel > 0) sel--;
            adjust_scroll(&sel, &scroll_top);
            full_draw(sel, scroll_top);
        } else if (b == 'j') {
            if (sel + 1 < TOTAL_HELP_ENTRIES) sel++;
            adjust_scroll(&sel, &scroll_top);
            full_draw(sel, scroll_top);
        } else if (b == 'g') {
            sel = 0;
            adjust_scroll(&sel, &scroll_top);
            full_draw(sel, scroll_top);
        } else if (b == 'G') {
            if (TOTAL_HELP_ENTRIES > 0) sel = TOTAL_HELP_ENTRIES - 1;
            adjust_scroll(&sel, &scroll_top);
            full_draw(sel, scroll_top);
        }
    }

    tui_set_resize_callback(NULL);
    memset(&g_active_helps_ctx, 0, sizeof(g_active_helps_ctx));
    tui_clear_screen();
    tui_exit_alt();
    platform_raw_mode_disable();

    *exit_code = 0;
    return 1;
}
