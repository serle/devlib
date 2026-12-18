/* libfxset_nvme: the other of the two. It uses libfxset_env's fxset_env_base, and records
 * nothing: the two use each other, so no order of single opens exists. */
extern int fxset_env_base(void);
int fxset_nvme_id(void) { return 2; }
int fxset_connect(void) { return fxset_env_base() + 1; }
