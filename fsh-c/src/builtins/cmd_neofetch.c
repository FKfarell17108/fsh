#include "builtins/cmd_neofetch.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysinfo.h>
#include <sys/utsname.h>
#include <unistd.h>

static void get_neofetch_path(char *out, size_t out_sz) {
    const char *home = getenv("HOME");
    if (!home || !home[0]) {
        home = ".";
    }
    snprintf(out, out_sz, "%s/.fsh_neofetch", home);
}

int neofetch_is_enabled(void) {
    char path[512];
    get_neofetch_path(path, sizeof(path));
    FILE *f = fopen(path, "r");
    if (!f) {
        return 0;
    }
    char buf[32] = {0};
    if (fgets(buf, sizeof(buf), f)) {
        size_t len = strlen(buf);
        while (len > 0 && (buf[len - 1] == '\n' || buf[len - 1] == '\r' || buf[len - 1] == ' ')) {
            buf[--len] = '\0';
        }
    }
    fclose(f);
    return strcmp(buf, "on") == 0;
}

static int set_neofetch_state(const char *state) {
    char path[512];
    get_neofetch_path(path, sizeof(path));
    FILE *f = fopen(path, "w");
    if (!f) {
        return 0;
    }
    fprintf(f, "%s\n", state);
    fclose(f);
    return 1;
}

static void get_os_pretty(char *out, size_t out_sz, const struct utsname *uts) {
    FILE *f = fopen("/etc/os-release", "r");
    if (f) {
        char line[256];
        while (fgets(line, sizeof(line), f)) {
            if (strncmp(line, "PRETTY_NAME=", 12) == 0) {
                char *val = line + 12;
                if (*val == '"') val++;
                size_t len = strlen(val);
                while (len > 0 && (val[len - 1] == '\n' || val[len - 1] == '\r' || val[len - 1] == '"' || val[len - 1] == ' ')) {
                    val[--len] = '\0';
                }
                snprintf(out, out_sz, "%s", val);
                fclose(f);
                return;
            }
        }
        fclose(f);
    }
    snprintf(out, out_sz, "%s", uts->sysname);
}

static void get_uptime_str(char *out, size_t out_sz, long uptime_secs) {
    long h = uptime_secs / 3600;
    long m = (uptime_secs % 3600) / 60;
    if (h > 0) {
        snprintf(out, out_sz, "%ldh %ldm", h, m);
    } else {
        snprintf(out, out_sz, "%ldm", m);
    }
}

static void get_ram_str(char *out, size_t out_sz, const struct sysinfo *si) {
    unsigned long long total = (unsigned long long)si->totalram * (unsigned long long)si->mem_unit;
    unsigned long long free_ram = (unsigned long long)si->freeram * (unsigned long long)si->mem_unit;
    unsigned long long used = total > free_ram ? total - free_ram : 0;

    double used_gb = (double)used / (1024.0 * 1024.0 * 1024.0);
    double total_gb = (double)total / (1024.0 * 1024.0 * 1024.0);
    snprintf(out, out_sz, "%.1f GB / %.1f GB", used_gb, total_gb);
}

static const char *const FSH_LOGO[17] = {
    "                           ",
    "                           ",
    "  ███████╗███████╗██╗  ██╗ ",
    "  ██╔════╝██╔════╝██║  ██║ ",
    "  █████╗  ███████╗███████║ ",
    "  ██╔══╝  ╚════██║██╔══██║ ",
    "  ██║     ███████║██║  ██║ ",
    "  ╚═╝     ╚══════╝╚═╝  ╚═╝ ",
    "                           ",
    "                           ",
    "                           ",
    "                           ",
    "                           ",
    "                           ",
    "                           ",
    "                           ",
    "                           "
};

void neofetch_print(void) {
    struct utsname uts;
    memset(&uts, 0, sizeof(uts));
    uname(&uts);

    struct sysinfo si;
    memset(&si, 0, sizeof(si));
    sysinfo(&si);

    const char *user = getenv("USER");
    if (!user || !user[0]) {
        user = getlogin();
    }
    if (!user || !user[0]) {
        user = "user";
    }

    char os_str[128];
    get_os_pretty(os_str, sizeof(os_str), &uts);

    char uptime_str[64];
    get_uptime_str(uptime_str, sizeof(uptime_str), si.uptime);

    char ram_str[64];
    get_ram_str(ram_str, sizeof(ram_str), &si);

    char info[9][256];
    int info_count = 0;

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[36;1m%s\x1b[0m\x1b[90m@\x1b[0m\x1b[36;1m%s\x1b[0m", user, uts.nodename);

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[2m────────────────────────────────────────\x1b[0m");

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[36mOS     \x1b[0m \x1b[37m%s\x1b[0m", os_str);

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[36mKernel \x1b[0m \x1b[37m%s\x1b[0m", uts.release);

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[36mUptime \x1b[0m \x1b[37m%s\x1b[0m", uptime_str);

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[36mMemory \x1b[0m \x1b[37m%s\x1b[0m", ram_str);

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[36mShell  \x1b[0m \x1b[37mfsh v0.1.0\x1b[0m");

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[2m────────────────────────────────────────\x1b[0m");

    snprintf(info[info_count++], sizeof(info[0]),
             "  \x1b[90mby Farell Kurniawan · github.com/FKfarell17108\x1b[0m");

    int logo_total = 17;
    int pad_top = (info_count - (logo_total - 9)) / 2;
    if (pad_top < 0) pad_top = 0;

    printf("\n");
    for (int i = 0; i < info_count; i++) {
        int logo_idx = i - pad_top + 2;
        const char *logo_line = "                           ";
        int is_logo_art = 0;
        if (logo_idx >= 0 && logo_idx < logo_total) {
            logo_line = FSH_LOGO[logo_idx];
            if (logo_idx >= 2 && logo_idx <= 7) {
                is_logo_art = 1;
            }
        }

        if (is_logo_art) {
            printf("\x1b[36m%s\x1b[0m  %s\n", logo_line, info[i]);
        } else {
            printf("\x1b[2m%s\x1b[0m  %s\n", logo_line, info[i]);
        }
    }
    printf("\n");
}

static void print_usage(void) {
    printf("\n\x1b[1m Neofetch Manager\x1b[0m\n");
    printf("\x1b[90m usage: neofetch <command>\x1b[0m\n\n");
    printf(" \x1b[36mpreview\x1b[0m  Show neofetch\n");
    printf(" \x1b[36mon\x1b[0m       Enable neofetch to show on every startup\n");
    printf(" \x1b[36moff\x1b[0m      Disable neofetch on startup\n\n");
}

int cmd_neofetch(int argc, char **args, int *exit_code) {
    *exit_code = 0;

    if (argc <= 1) {
        neofetch_print();
        return 1;
    }

    const char *sub = args[1];
    if (strcmp(sub, "on") == 0) {
        set_neofetch_state("on");
        printf("status: \x1b[32mneofetch on\x1b[0m\n");
        return 1;
    }
    if (strcmp(sub, "off") == 0) {
        set_neofetch_state("off");
        printf("status: \x1b[31mneofetch off\x1b[0m\n");
        return 1;
    }
    if (strcmp(sub, "preview") == 0) {
        neofetch_print();
        return 1;
    }

    print_usage();
    return 1;
}
