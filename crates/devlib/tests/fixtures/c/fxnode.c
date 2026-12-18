/* libfxnode: a library that versions every symbol, as libibverbs and libxdp do.
 * Shared, its version script binds each symbol to a node; static (-DFXNODE_STATIC), the same
 * code carries no node at all. */
#ifdef FXNODE_STATIC
int fxnode_a(void) { return 12; }
#else
/* fxnode_a has two forms: the old one at FXNODE_1.1, the current one (the default) at 1.12. */
__attribute__((symver("fxnode_a@FXNODE_1.1"))) int fxnode_a_1_1(void) { return 1; }
__attribute__((symver("fxnode_a@@FXNODE_1.12"))) int fxnode_a_1_12(void) { return 12; }
#endif
int fxnode_b(void) { return 9; }
int fxnode_c(void) { return 3; }
int fxnode_private(void) { return -1; }
