/* libfxbroken: a library that cannot load, because its dependency, libfxgone.so.1, is removed
 * once it is linked. Its file is there; the loader refuses it for want of the dependency. */
int fxgone(void);

int fxbroken_version(int *out) { *out = fxgone(); return 0; }
