#!/bin/sh
# From the repository root in an isolated Linux CI checkout with the pinned
# compiler and cached dependencies. An already configured SDK runner also works.
set -eu
cargo -V | grep -F 'huacnlee/cargo 0.103.0-1'
rustc -V | grep -F 'rustc 1.100.1 '
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false
export CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1
ulimit -c 0
run() {
    component=$1
    expected=$2
    shift 2
    echo "$component: expecting $expected tests"
    output=$(timeout 240 cargo test --offline --locked --manifest-path \
        "components/$component/Cargo.toml" "$@") || {
        printf '%s\n' "$output"
        return 1
    }
    printf '%s\n' "$output"
    printf '%s\n' "$output" | grep -F "test result: ok. $expected passed; 0 failed;" >/dev/null
}
run ubus 7 --lib -- frame_budget pending_credit synchronous_reply lookup_reduction \
    notification_correlates queued_invokes notification_disconnect
run rpcd 10 --bin rpcd-rs -- reconnect_tests:: delayed::tests:: mtd_ proc_mtd
run httpd 5 --bin httpd-rs -- list_limits diagnostic_inventory rpc_envelopes \
    call_envelopes failed_batch_writer
run procd 10 --lib -- hotplug_job_limits env_names_follow environment_merge_preserves \
    synchronous_caller_is_rejected trigger::tests::
run dnsmasq 4 --lib -- --exact \
    dump::tests::backlog_holds_the_full_credit_until_a_record_leaves \
    dump::tests::notices_coalesce_without_formatting_and_recover_on_drain \
    dump::tests::record_size_checks_wire_lengths_before_construction \
    dump::tests::selected_query_and_reply_masks_preserve_pcap_records
