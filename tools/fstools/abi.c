/* Compile, never execute. Gate the platform module's Linux ABI constants
 * against the actual Filogic SDK headers independently of Rust layout. */
#include <stddef.h>
#include <stdint.h>
#include <linux/ioctl.h>
#include <linux/loop.h>
#include <mtd/ubi-user.h>

_Static_assert(sizeof(void *) == 8, "LP64");
_Static_assert(UBI_IOCEBISMAP == 0x80044f05UL, "logical eraseblock mapping");
_Static_assert(_IOC_SIZE(UBI_IOCEBISMAP) == sizeof(int32_t), "s32");
_Static_assert(LOOP_CONFIGURE == 0x4c0a && LO_FLAGS_AUTOCLEAR == 4, "loop setup");
_Static_assert(sizeof(struct loop_config) == 304, "loop_config size");
_Static_assert(offsetof(struct loop_config, fd) == 0, "backing descriptor");
_Static_assert(offsetof(struct loop_config, info.lo_offset) == 32, "offset");
_Static_assert(offsetof(struct loop_config, info.lo_flags) == 60, "flags");
