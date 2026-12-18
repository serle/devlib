/* libfxlie: an LD_PRELOAD library whose fxtick_version lies: anything that looks the version up
 * through the global scope finds this one first. */
int fxtick_version(int *out) { *out = 99900; return 0; }
