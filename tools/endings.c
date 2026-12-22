/* Checks our endgame table answers against Fathom (MIT licence), which is fetched for this and is
 * not part of the engine. Reads lines of "FEN;result;distance" and reports every difference. */
#include "tbprobe.c"

#include <ctype.h>

static int read_line(const char *line, Pos *pos, int *result, int *distance) {
    memset(pos, 0, sizeof *pos);
    int square = 56;
    const char *c = line;
    for (; *c && *c != ' '; c++) {
        if (*c == '/') {
            square -= 16;
        } else if (isdigit((unsigned char)*c)) {
            square += *c - '0';
        } else {
            uint64_t bit = 1ULL << square++;
            if (isupper((unsigned char)*c)) pos->white |= bit; else pos->black |= bit;
            switch (tolower((unsigned char)*c)) {
                case 'k': pos->kings |= bit; break;
                case 'q': pos->queens |= bit; break;
                case 'r': pos->rooks |= bit; break;
                case 'b': pos->bishops |= bit; break;
                case 'n': pos->knights |= bit; break;
                case 'p': pos->pawns |= bit; break;
                default: return 0;
            }
        }
    }
    pos->turn = c[1] == 'w';
    /* " w - " and then the en passant square. */
    c += 5;
    if (*c != '-') pos->ep = (uint8_t)((c[1] - '1') * 8 + (c[0] - 'a'));
    c = strchr(c, ';');
    if (c && !strncmp(c, ";none", 5)) return 1;
    return c && sscanf(c, ";%d;%d", result, distance) == 2 ? 2 : 0;
}

int main(int argc, char **argv) {
    if (argc != 2 || !tb_init(argv[1])) return 2;
    char line[256];
    long count = 0, wrong = 0, passing = 0, none = 0;
    while (fgets(line, sizeof line, stdin)) {
        Pos pos;
        int result, distance, success = 0;
        int answered = read_line(line, &pos, &result, &distance);
        if (!answered) {
            fprintf(stderr, "cannot read %s", line);
            return 2;
        }
        count++;
        passing += pos.ep != 0;
        int fathom_result = probe_wdl(&pos, &success), fathom_distance = 0;
        if (success) fathom_distance = probe_dtz(&pos, &success);
        /* With a table missing, whether there is an answer depends on the order of the search. */
        int same = !success || (answered == 2 && fathom_result == result && fathom_distance == distance);
        none += !success;
        if (!same && wrong++ < 20) {
            printf("Fathom: %d;%d;%d  ours: %s", success, fathom_result, fathom_distance, line);
        }
    }
    printf("%ld positions, %ld with en passant, %ld need a missing table, %ld different\n",
           count, passing, none, wrong);
    return wrong != 0 || count == 0;
}
