// SPDX-License-Identifier: GPL-2.0-only
/* Link the unchanged vendor source in the same guest. Rename only symbols
 * which also exist in the candidate. Their private structs need not agree. */
#ifdef OWRT_RUST_PPE
#error C oracle must use the original ABI
#endif
#define mtk_ppe_init original_init
#define mtk_ppe_deinit original_deinit
#define mtk_ppe_start original_start
#define mtk_ppe_stop original_stop
#define mtk_ppe_prepare_reset original_reset
#define mtk_ppe_update_mtu original_mtu
#define __mtk_ppe_check_skb original_rx
#define mtk_flow_offload_cmd original_tc
#define mtk_eth_setup_tc original_setup_tc
#define mtk_eth_offload_init original_offload_init
#define lab_state c_lab
#define LAB_NAME "original"
#include "driver.h"
