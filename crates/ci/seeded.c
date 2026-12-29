/* Preloaded into a test program (docs/plans/ci-seeds.md): what is random in it
 * comes from a number, so that the same program with the same number does the
 * same, and a run that failed can be had again.
 *
 * INIM_SEED   the number. Absent: nothing of what follows but the last lines.
 * INIM_CLOCK  "real": the wall clock stays as it is.
 * INIM_SEEDS  a file that gets a line for each program that has a number.
 *
 * Random bytes are made of the number, of the test that asks, by its full name,
 * of the place in the program from which it asks and of the how-manieth time it
 * does so from there. So it does not matter which tests run beside it, or that it
 * runs alone: what all tests of a program share is made once, by the test that
 * needs it first, and that one goes on as it would have without. A thread that a
 * test starts goes by the test and by the how-manieth it is; one whose name begins
 * with "once " by that name, for what is made once and is not the same each time.
 *
 * Wall clock, in the thread of a test: it stands still at a second of 2026-12-29
 * that the number chooses. (Whoever waits for it to go on sees it do so after
 * 100 000 looks.) Threads that a test starts have the real one, and so has the
 * monotonic clock everywhere.
 *
 * OpenMLS makes the keys of a commit in several threads at once, out of one stream
 * of random bytes: there is one such thread.
 *
 * mlock and munlock do nothing in any case. SQLCipher calls them for every piece
 * of memory, which was more than half of the time of a test.
 *
 * Programs that a test starts get nothing of all this. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <elf.h>
#include <execinfo.h>
#include <fcntl.h>
#include <link.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/random.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#define DAY 1798502400ull /* 2026-12-29 00:00:00 UTC */
#define TESTS 4096
#define CALLS 12     /* so many functions say from where something is asked */
#define PLACES 1024  /* of one thread; a power of two */

static int on, real_clock;
static uint64_t seed;
static uintptr_t program; /* where it is in memory */
static struct function {
  uint64_t at, name;
} *functions; /* of the program, by address, with a hash of the name */
static size_t functions_n;
static char *names[TESTS]; /* the tests, in the order in which they are begun */
static int names_n, begun;

struct place {
  uint64_t is, times;
};

/* depth 0: the program's first thread; 1: a test's; 2 and more: what those start */
static __thread struct {
  int known, depth, asking;
  uint64_t id, children, *parents, looks;
  struct place *places;
} me;

static uint64_t mix(uint64_t *x) { /* splitmix64 */
  uint64_t z = (*x += 0x9e3779b97f4a7c15ull);
  z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9ull;
  z = (z ^ (z >> 27)) * 0x94d049bb133111ebull;
  return z ^ (z >> 31);
}

static uint64_t hash(const char *c) { /* FNV-1a */
  uint64_t h = 0xcbf29ce484222325ull;
  for (; *c; c++) h = (h ^ (uint8_t)*c) * 0x100000001b3ull;
  return h;
}

/* The names a run with these arguments goes through: the harness lists them.
 * `more` is one more argument for it, or empty. */
static int list(char *line, size_t n, const char *more, char **out, int max) {
  char cmd[8192] = "exec 2>/dev/null; ";
  size_t at = strlen(cmd);
  for (size_t i = 0; i < n; i += strlen(line + i) + 1) {
    if (at + 3 >= sizeof cmd) return 0;
    cmd[at++] = '\'';
    for (const char *c = line + i; *c; c++) {
      if (*c == '\'' || at + 3 >= sizeof cmd) return 0;
      cmd[at++] = *c;
    }
    cmd[at++] = '\'', cmd[at++] = ' ';
  }
  if (snprintf(cmd + at, sizeof cmd - at, "--list --format terse %s", more) >= (int)(sizeof cmd - at)) return 0;
  FILE *p = popen(cmd, "r");
  if (!p) return 0;
  char *l = NULL;
  size_t cap = 0;
  int k = 0;
  while (getline(&l, &cap, p) > 0) {
    char *end = strstr(l, ": test\n");
    if (!end || k == max) continue;
    *end = 0;
    out[k++] = strdup(l);
  }
  free(l);
  pclose(p);
  return k;
}

static int first_object(struct dl_phdr_info *i, size_t n, void *p) {
  (void)n, (void)p;
  program = i->dlpi_addr;
  return 1;
}

static int by_address(const void *a, const void *b) {
  const struct function *x = a, *y = b; /* two names for one: always in the same order */
  return x->at != y->at ? (x->at > y->at) - (x->at < y->at) : (x->name > y->name) - (x->name < y->name);
}

/* A hash of the name of a function, as rustc (RFC 2603) or a C compiler wrote it.
 * Not of what in it changes with how or where the program is built: the marks of
 * crates, where in the name something stood before, the crate for which a generic
 * function was made, which comes last, and what LLVM adds behind a dot. */
#define TAKE (h = (h ^ (uint8_t)*c++) * 0x100000001b3ull)
static uint64_t of_name(const char *c) {
  uint64_t h = hash(""), before = h;
  if (strncmp(c, "_R", 2)) return hash(c);
  for (char last = 0; *c && *c != '.';) {
    int crate = *c == 'C';
    if (crate) before = h, TAKE;
    if (*c == 's' || *c == 'B' || *c == 'L' || *c == 'G') { /* a number with 62 digits */
      int same = *c == 's' && !crate;
      while (*c && *c != '_') {
        if (same) TAKE;
        else c++;
      }
      c += *c == '_';
    } else if (last >= 'a' && last <= 'z' && *c >= '0' && *c <= '9') { /* the value of a constant */
      while (*c && *c != '_') TAKE;
    } else if (!crate && (*c < '0' || *c > '9')) {
      last = *c, TAKE;
      continue;
    }
    last = 0;
    if (*c >= '0' && *c <= '9') { /* a word: its length, `_` if it begins like a number, itself */
      size_t n = strtoul(c, (char **)&c, 10);
      c += *c == '_';
      while (n-- && *c) TAKE;
      if (crate && (!*c || *c == '.')) return before;
    }
  }
  return h;
}

/* The program's functions. A place in it goes by their names: addresses are
 * others when the program is built in another directory. */
static void read_functions(void) {
  int f = open("/proc/self/exe", O_RDONLY | O_CLOEXEC);
  struct stat st;
  if (f < 0 || fstat(f, &st)) return;
  const char *b = mmap(NULL, st.st_size, PROT_READ, MAP_PRIVATE, f, 0);
  close(f);
  if (b == MAP_FAILED) return;
  const Elf64_Ehdr *e = (const void *)b;
  const Elf64_Shdr *sh = (const void *)(b + e->e_shoff);
  for (int i = 0; i < e->e_shnum; i++) {
    if (sh[i].sh_type != SHT_SYMTAB) continue;
    const Elf64_Sym *y = (const void *)(b + sh[i].sh_offset);
    const char *text = b + sh[sh[i].sh_link].sh_offset;
    size_t n = sh[i].sh_size / sizeof *y;
    functions = malloc(n * sizeof *functions);
    for (size_t k = 0; functions && k < n; k++)
      if (ELF64_ST_TYPE(y[k].st_info) == STT_FUNC && y[k].st_value)
        functions[functions_n++] = (struct function){y[k].st_value, of_name(text + y[k].st_name)};
  }
  munmap((void *)b, st.st_size);
  qsort(functions, functions_n, sizeof *functions, by_address);
}

__attribute__((constructor)) static void begin(void) {
  unsetenv("LD_PRELOAD"); /* before `list`: that is a program of its own */
  const char *s = getenv("INIM_SEED"), *c = getenv("INIM_CLOCK"), *f = getenv("INIM_SEEDS");
  if (!s || !*s) return;
  seed = strtoull(s, NULL, 10);
  real_clock = c && !strcmp(c, "real");
  if (!real_clock) setenv("RAYON_NUM_THREADS", "1", 1);
  dl_iterate_phdr(first_object, NULL);
  read_functions();

  char line[4096];
  FILE *p = fopen("/proc/self/cmdline", "r");
  size_t n = p ? fread(line, 1, sizeof line - 1, p) : 0;
  if (p) fclose(p);
  line[n] = 0;
  int all = 0; /* those that are ignored as a rule are run too, or alone */
  for (size_t i = 0; i < n; i += strlen(line + i) + 1)
    all |= !strcmp(line + i, "--ignored") || !strcmp(line + i, "--include-ignored");
  if (n && n < sizeof line - 1) {
    static char *not[TESTS];
    names_n = list(line, n, "", names, TESTS);
    int not_n = all ? 0 : list(line, n, "--ignored", not, TESTS), k = 0;
    for (int i = 0; i < names_n; i++) {
      int j = 0;
      while (j < not_n && strcmp(names[i], not[j])) j++;
      if (j == not_n) names[k++] = names[i];
    }
    names_n = k;
  }
  p = f && *f ? fopen(f, "a") : NULL;
  if (p) {
    fprintf(p, "%s seed=%llu clock=%s tests=%d\n", line, (unsigned long long)seed, real_clock ? "real" : "seed", names_n);
    fclose(p);
  }
  on = 1;
}

static void know(void) {
  if (me.known) return;
  /* only the first thread comes here without having been told who it is; a test
   * that is alone may run in it */
  me.known = 1;
  me.id = names_n == 1 ? hash(names[0]) : hash("");
}

struct start {
  void *(*f)(void *);
  void *a;
  uint64_t id, *parents;
  int depth;
};

static void *start(void *p) {
  struct start s = *(struct start *)p;
  free(p);
  me.known = 1, me.depth = s.depth, me.id = s.id, me.parents = s.parents;
  void *r = s.f(s.a);
  free(me.places), me.places = NULL;
  return r;
}

int pthread_create(pthread_t *t, const pthread_attr_t *a, void *(*f)(void *), void *arg) {
  static int (*real)(pthread_t *, const pthread_attr_t *, void *(*)(void *), void *);
  if (!real) real = dlsym(RTLD_NEXT, "pthread_create");
  struct start *s = on ? malloc(sizeof *s) : NULL;
  if (!s) return real(t, a, f, arg);
  know();
  *s = (struct start){f, arg, 0, &me.children, me.depth + 1};
  if (me.depth == 0) {
    int k = begun++;
    s->id = k < names_n ? hash(names[k]) : (uint64_t)k;
  } else {
    uint64_t x = me.id ^ ++me.children;
    s->id = mix(&x);
  }
  int r = real(t, a, start, s);
  if (r) free(s);
  return r;
}

/* For what is made once for all tests, by whichever needs it first and then
 * waits for it: made of the name alone, with the clock of a test, and not one of
 * the threads that test starts. */
int pthread_setname_np(pthread_t t, const char *name) {
  static int (*real)(pthread_t, const char *);
  if (!real) real = dlsym(RTLD_NEXT, "pthread_setname_np");
  if (on && me.depth > 1 && !strncmp(name, "once ", 5) && pthread_equal(t, pthread_self()))
    me.depth = 1, me.id = hash(name), --*me.parents;
  return real(t, name);
}

/* From where in the program this is asked for the how-manieth time. */
static uint64_t place(void) {
  void *f[2 * CALLS];
  uint64_t h = 0xcbf29ce484222325ull;
  int n = backtrace(f, 2 * CALLS), k = 0;
  for (int i = 0; i < n && k < CALLS; i++) {
    uint64_t a = (uintptr_t)f[i] - program, lo = 0, hi = functions_n;
    while (hi - lo > 1) {
      uint64_t m = (lo + hi) / 2;
      *(functions[m].at < a ? &lo : &hi) = m;
    }
    /* (what is not of the program is far beyond its last function) */
    if (hi < functions_n && functions[lo].at < a) h = (h ^ functions[lo].name) * 0x100000001b3ull, k++;
  }
  if (!h) h = 1;
  if (!me.places) me.places = calloc(PLACES, sizeof *me.places);
  uint64_t at = h, tried = 0;
  if (me.places) {
    struct place *p;
    while (p = &me.places[at++ & (PLACES - 1)], p->is && p->is != h && ++tried < PLACES) {}
    p->is = p->is ? p->is : h;
    h ^= ++p->times * 0x9e3779b97f4a7c15ull;
  }
  return h;
}

static void fill(int hashes, unsigned char *b, size_t n) {
  know();
  if (!n) return;
  /* the keys of std's hash maps are asked for once in a thread, by the first */
  uint64_t x = me.id ^ (seed * 0x2545f4914f6cdd1dull);
  if (!hashes && !me.asking) {
    me.asking = 1; /* the first `backtrace` loads a library */
    uint64_t p = place();
    x ^= mix(&p);
    me.asking = 0;
  }
  me.looks = 0;
  while (n) {
    uint64_t v = mix(&x);
    size_t k = n < 8 ? n : 8;
    memcpy(b, &v, k);
    b += k, n -= k;
  }
}

ssize_t getrandom(void *b, size_t n, unsigned f) {
  static ssize_t (*real)(void *, size_t, unsigned);
  if (on) return fill(f & GRND_INSECURE, b, n), (ssize_t)n;
  if (!real) real = dlsym(RTLD_NEXT, "getrandom");
  return real(b, n, f);
}

int getentropy(void *b, size_t n) {
  static int (*real)(void *, size_t);
  if (on) return fill(0, b, n), 0;
  if (!real) real = dlsym(RTLD_NEXT, "getentropy");
  return real(b, n);
}

long syscall(long nr, ...) {
  static long (*real)(long, ...);
  long a[6];
  va_list l;
  va_start(l, nr);
  for (int i = 0; i < 6; i++) a[i] = va_arg(l, long);
  va_end(l);
  if (on && nr == SYS_getrandom) return fill(a[2] & GRND_INSECURE, (unsigned char *)a[0], (size_t)a[1]), a[1];
  if (!real) real = dlsym(RTLD_NEXT, "syscall");
  return real(nr, a[0], a[1], a[2], a[3], a[4], a[5]);
}

/* The clock of a test, if this is its thread. */
static int still(struct timespec *t, int look) {
  if (!on || real_clock) return 0;
  know();
  if (me.depth > 1) return 0;
  uint64_t x = seed ^ 0x5bd1e995ull, ms = (DAY + mix(&x) % 86400) * 1000;
  me.looks += look;
  if (me.looks > 100000) ms += me.looks - 100000;
  t->tv_sec = (time_t)(ms / 1000), t->tv_nsec = (long)(ms % 1000) * 1000000;
  return 1;
}

int clock_gettime(clockid_t id, struct timespec *t) {
  static int (*real)(clockid_t, struct timespec *);
  if ((id == CLOCK_REALTIME || id == CLOCK_REALTIME_COARSE) && still(t, 1)) return 0;
  if (!real) real = dlsym(RTLD_NEXT, "clock_gettime");
  return real(id, t);
}

/* These two are OpenSSL's and SQLite's, which look all the time. */
time_t time(time_t *p) {
  struct timespec t;
  if (!still(&t, 0)) clock_gettime(CLOCK_REALTIME, &t);
  if (p) *p = t.tv_sec;
  return t.tv_sec;
}

int gettimeofday(struct timeval *restrict v, void *restrict z) {
  (void)z;
  struct timespec t;
  if (!still(&t, 0)) clock_gettime(CLOCK_REALTIME, &t);
  v->tv_sec = t.tv_sec, v->tv_usec = t.tv_nsec / 1000;
  return 0;
}

int mlock(const void *p, size_t n) { return (void)p, (void)n, 0; }
int munlock(const void *p, size_t n) { return (void)p, (void)n, 0; }
