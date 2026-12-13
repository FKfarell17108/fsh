#ifndef FSH_CMD_NEOFETCH_H
#define FSH_CMD_NEOFETCH_H

int cmd_neofetch(int argc, char **args, int *exit_code);
int neofetch_is_enabled(void);
void neofetch_print(void);

#endif
