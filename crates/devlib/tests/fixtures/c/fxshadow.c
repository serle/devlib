/* libfxshadow: another library (another soname) that defines fxtick, as an interposer would. */
int fxtick(void) { return -7; }
/* And fxpair_b, the second object's witness of the FxPair library, as a shadow would. */
int fxpair_b(void) { return -2; }
