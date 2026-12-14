/* Threshold and failure-propagation tests, not an entropy assessment.
 * This TU forces a missing clock. No source output may be produced. */
#define JENT_PRIVATE_COMPILE
#include "../../components/entropy/platform/vendor/jitterentropy.h"
#define jent_get_nstime(out) (*(out) = 0)
#include "../../components/entropy/platform/jitter.c"

int main(void)
{
    struct rand_data ec = { .osr = 1, .fips_enabled = jent_fips_enabled() };
    unsigned char out[64] = {0};
    if (owrt_jitter(out) != ENOTIME || !ec.fips_enabled || sha3_tester())
        return 1;
    for (size_t i = 0; i < sizeof(out); ++i)
        if (out[i]) return 2;

    /* Count a base observation, then test on both sides of the actual
     * Jitter 3.0.0 APT cutoff and check the sticky latch across reset. */
    jent_apt_insert(&ec, 0);
    for (unsigned i = 1; i < 325; ++i)
        jent_apt_insert(&ec, 0);
    if (jent_health_failure(&ec)) return 3;
    jent_apt_insert(&ec, 0);
    if (!jent_health_failure(&ec)) return 4;
    jent_apt_reset(&ec, 0);
    if (!jent_health_failure(&ec)) return 5;

    for (unsigned osr = 1; osr <= 4; ++osr) {
        struct rand_data r = { .osr = osr, .fips_enabled = jent_fips_enabled() };
        for (unsigned n = 1; n < osr * 31; ++n)
            jent_rct_insert(&r, 1);
        if (jent_health_failure(&r)) return 6;
        jent_rct_insert(&r, 1);
        if (!jent_health_failure(&r) || !jent_rct_failure(&r)) return 7;
        jent_rct_insert(&r, 0);
        if (!jent_health_failure(&r)) return 8;
    }
    return 0;
}
