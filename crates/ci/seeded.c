/* Preloaded into a test program (docs/plans/ci-seeds.md): what is random in it
 * comes from a number, so that the same program with the same number does the
 * same, and a run that failed can be had again.
 *
 * INIM_SEED   the number. Absent: nothing of what follows but the last lines.
 * INIM_CLOCK  "real": the wall clock stays as it is.
 * INIM_SEEDS  a file that gets a line for each program that has a number.
 *
 * Random bytes: each thread has a stream of its own, made of the number and of
 * the test it belongs to, by the test's full name. A thread that a test starts
 * goes by the test and by the how-manieth it is. What all tests of a program share
 * is made of the bytes of the test that needs it first, so a test may do something
 * else in a whole program than alone.
 *
 * Wall clock, in the thread of a test: it begins at a second of 2026-12-29 that
 * the number chooses and goes on by 1 ms each time it is read. Threads that a
 * test starts have the real one, and so has the monotonic clock everywhere.
 *
 * mlock and munlock do nothing in any case. SQLCipher calls them for every piece
 * of memory, which was more than half of the time of a test.
 *
 * Programs that a test starts get nothing of all this. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#define DAY 1798502400ull /* 2026-12-29 00:00:00 UTC */
#define TESTS 4096

static int on, real_clock;
static uint64_t seed;
static char *names[TESTS]; /* the tests, in the order in which they are begun */
static int names_n, begun;

/* depth 0: the program's first thread; 1: a test's; 2 and more: what those start */
static __thread struct {
  int known, depth, streaming;
  uint64_t id, children, s[4], ms;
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

static uint64_t rotl(uint64_t x, int k) { return (x << k) | (x >> (64 - k)); }

static uint64_t next(void) { /* xoshiro256** */
  uint64_t *s = me.s, r = rotl(s[1] * 5, 7) * 9, t = s[1] << 17;
  s[2] ^= s[0], s[3] ^= s[1], s[1] ^= s[2], s[0] ^= s[3], s[2] ^= t, s[3] = rotl(s[3], 45);
  return r;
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

__attribute__((constructor)) static void begin(void) {
  unsetenv("LD_PRELOAD"); /* before `list`: that is a program of its own */
  const char *s = getenv("INIM_SEED"), *c = getenv("INIM_CLOCK"), *f = getenv("INIM_SEEDS");
  if (!s || !*s) return;
  seed = strtoull(s, NULL, 10);
  real_clock = c && !strcmp(c, "real");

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
  uint64_t id;
  int depth;
};

static void *start(void *p) {
  struct start s = *(struct start *)p;
  free(p);
  me.known = 1, me.depth = s.depth, me.id = s.id;
  return s.f(s.a);
}

int pthread_create(pthread_t *t, const pthread_attr_t *a, void *(*f)(void *), void *arg) {
  static int (*real)(pthread_t *, const pthread_attr_t *, void *(*)(void *), void *);
  if (!real) real = dlsym(RTLD_NEXT, "pthread_create");
  struct start *s = on ? malloc(sizeof *s) : NULL;
  if (!s) return real(t, a, f, arg);
  know();
  *s = (struct start){f, arg, 0, me.depth + 1};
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

static void fill(unsigned char *b, size_t n) {
  if (!me.streaming) {
    know();
    uint64_t x = me.id ^ (seed * 0x2545f4914f6cdd1dull);
    for (int i = 0; i < 4; i++) me.s[i] = mix(&x);
    me.streaming = 1;
  }
  while (n) {
    uint64_t v = next();
    size_t k = n < 8 ? n : 8;
    memcpy(b, &v, k);
    b += k, n -= k;
  }
}

ssize_t getrandom(void *b, size_t n, unsigned f) {
  static ssize_t (*real)(void *, size_t, unsigned);
  if (on) return fill(b, n), (ssize_t)n;
  if (!real) real = dlsym(RTLD_NEXT, "getrandom");
  return real(b, n, f);
}

int getentropy(void *b, size_t n) {
  static int (*real)(void *, size_t);
  if (on) return fill(b, n), 0;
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
  if (on && nr == SYS_getrandom) return fill((unsigned char *)a[0], (size_t)a[1]), a[1];
  if (!real) real = dlsym(RTLD_NEXT, "syscall");
  return real(nr, a[0], a[1], a[2], a[3], a[4], a[5]);
}

int clock_gettime(clockid_t id, struct timespec *t) {
  static int (*real)(clockid_t, struct timespec *);
  if (on && !real_clock && (id == CLOCK_REALTIME || id == CLOCK_REALTIME_COARSE)) {
    know();
    if (me.depth < 2) {
      if (!me.ms) {
        uint64_t x = seed ^ 0x5bd1e995ull;
        me.ms = (DAY + mix(&x) % 86400) * 1000;
      }
      t->tv_sec = (time_t)(me.ms / 1000), t->tv_nsec = (long)(me.ms % 1000) * 1000000, me.ms++;
      return 0;
    }
  }
  if (!real) real = dlsym(RTLD_NEXT, "clock_gettime");
  return real(id, t);
}

time_t time(time_t *p) {
  struct timespec t;
  clock_gettime(CLOCK_REALTIME, &t);
  if (p) *p = t.tv_sec;
  return t.tv_sec;
}

int gettimeofday(struct timeval *restrict v, void *restrict z) {
  (void)z;
  struct timespec t;
  clock_gettime(CLOCK_REALTIME, &t);
  v->tv_sec = t.tv_sec, v->tv_usec = t.tv_nsec / 1000;
  return 0;
}

int mlock(const void *p, size_t n) { return (void)p, (void)n, 0; }
int munlock(const void *p, size_t n) { return (void)p, (void)n, 0; }
