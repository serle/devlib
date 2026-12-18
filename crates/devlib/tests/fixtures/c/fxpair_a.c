/* libfxpair_a: the first object of a two-object library; the version lives here. */
int fxpair_version(int *out) { *out = 100; return 0; }
int fxpair_a(void) { return 1; }
const char *fxpair_release(void) { return "1.2.0"; }
