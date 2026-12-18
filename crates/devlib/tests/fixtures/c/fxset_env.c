/* libfxset_env: one of two files that only load together. It uses libfxset_nvme's
 * fxset_nvme_id and libfxset_sum's fxset_sum, and records neither. */
extern int fxset_nvme_id(void);
extern int fxset_sum(int a, int b);
int fxset_env_base(void) { return 40; }
int fxset_env_init(void) { return fxset_sum(fxset_env_base(), fxset_nvme_id()); }
