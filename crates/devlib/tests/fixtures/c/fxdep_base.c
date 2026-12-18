/* libfxdep_base: a dependency of libfxdep that defines the version function libfxdep's
 * declaration names, which libfxdep itself lacks. */
int fxdep_version(int *out) { *out = 777; return 0; }
