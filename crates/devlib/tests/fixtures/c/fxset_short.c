/* libfxset_short: uses fxset_gone_value, which only libfxset_gone defines, a file that is
 * never built: a set that leaves that file out is a file short. */
extern int fxset_gone_value(void);
int fxset_short(void) { return fxset_gone_value(); }
