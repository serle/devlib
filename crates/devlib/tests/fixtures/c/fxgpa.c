/* libfxgpa: entries through a getter at a version, as CUDA's cuGetProcAddress gives them, and
 * per device, as Vulkan's vkGetDeviceProcAddr does. */
#include <string.h>

int fxgpa_version(int *out) { *out = 300; return 0; }

/* fxgpa_ctx changed at 200: a table written against 100 must get the first form. */
int fxgpa_ctx_v1(void) { return 1; }
int fxgpa_ctx_v2(int extra) { return 2 + extra; }
int fxgpa_dev_entry(void) { return 42; }
/* fxgpa_new is new at 300: asked for at an older version, the getter has no such entry. */
int fxgpa_new_v1(void) { return 300; }

int fxgpa_get(const char *name, void **out, int version) {
    *out = 0;
    if (strcmp(name, "fxgpa_ctx") == 0) {
        *out = version >= 200 ? (void *)fxgpa_ctx_v2 : (void *)fxgpa_ctx_v1;
        return 0;
    }
    if (strcmp(name, "fxgpa_new") == 0 && version >= 300) {
        *out = (void *)fxgpa_new_v1;
        return 0;
    }
    return 1;
}

void *fxgpa_device_get(void *device, const char *name) {
    if (device && strcmp(name, "fxgpa_dev") == 0) return (void *)fxgpa_dev_entry;
    return 0;
}
