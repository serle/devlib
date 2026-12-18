/* libfxtick: a fixture library whose copies can be counted. Every copy of this code in a
 * process has its own `counter`, so two counters that disagree mean two copies.
 * Built shared (libfxtick.so.1.2.0, soname libfxtick.so.1) and as three static archives, whose
 * symbols a test binary's link exports or cannot: libfxtick.a (default visibility),
 * libfxtick_hidden.a (-fvisibility=hidden: never exported) and libfxtick_partial.a (hidden but
 * for the version function, -DFXTICK_VERSION_VISIBLE). */
#ifdef FXTICK_VERSION_VISIBLE
#define VERSION_FN __attribute__((visibility("default")))
#else
#define VERSION_FN
#endif

static int counter;

/* One more tick; the count so far. */
int fxtick(void) { return ++counter; }

/* The count so far, without ticking. */
int fxtick_count(void) { return counter; }

/* CUDA's shape: int f(int*), 0 for success. 1.2.0 as 1000*major + 100*minor. */
VERSION_FN int fxtick_version(int *out) { *out = 10200; return 0; }

/* DPDK's shape: a string with leading text and a zero-padded part. */
const char *fxtick_release(void) { return "FXTICK 1.2.0030"; }

/* A version string with no version in it: what a reader refuses. */
const char *fxtick_garbled(void) { return "no version here"; }

/* NVSHMEM's shape: major, minor, patch. */
void fxtick_triple(int *major, int *minor, int *patch) { *major = 1; *minor = 2; *patch = 3; }

/* libbpf's shape: two functions, `unsigned f(void)` each, major and minor: 1.6. */
unsigned fxtick_major(void) { return 1; }
unsigned fxtick_minor(void) { return 6; }
