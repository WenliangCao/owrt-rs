/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Fixed, private adapter for the pinned OpenWrt Jitter RNG 3.0.0.
 * No scheduler, logging, injection, file I/O or entropy estimate here.
 */
#ifdef __OPTIMIZE__
#error "The Jitter RNG translation unit must be compiled without optimization"
#endif
#define JENT_PRIVATE_COMPILE
#include "vendor/jitterentropy.h"

/* Do not retry failed timer/health qualification with the optional
 * volatile-counter thread. Keep the public struct layout from the header. */
#undef JENT_CONF_ENABLE_INTERNAL_TIMER
/* Enable the existing APT/RCT failure gate regardless of /proc availability.
 * This is not a FIPS claim. Both the startup and output paths use it. */
#define jent_fips_enabled() 1
#include "vendor/jitterentropy-base.c"

int owrt_jitter(unsigned char out[64])
{
    if (jent_version() != 3000000U)
        return EPROGERR;
    int rc = jent_entropy_init();
    if (rc)
        return rc;
    struct rand_data *ec = jent_entropy_collector_alloc(1, 0);
    if (!ec)
        return -1;

    /* Fail closed even if the priming or final non-returned block fails. */
    ssize_t n = ec->health_failure ? -1 : jent_read_entropy(ec, (char *)out, 64);
    rc = (n == 64 && !ec->health_failure) ? 0 : -2;
    jent_entropy_collector_free(ec);
    return rc;
}
