pub(super) const BRAND: &str =
    r#"<i class="lx-mark" aria-hidden="true"><i></i><i></i><i></i><i></i></i>"#;

pub(crate) fn icon(name: &str) -> String {
    let drawing = match name {
        "dashboard" => "M3 3h7v9H3zM14 3h7v5h-7zM3 16h7v5H3zM14 12h7v9h-7z",
        "status" => "M2 12h5l3-8 4 16 3-8h5",
        "system" => "M3 6h5m4 0h9M3 12h10m4 0h4M3 18h2m4 0h12M8 4h4v4H8zM13 10h4v4h-4zM5 16h4v4H5z",
        "services" => "m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5",
        "network" => {
            "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M2 12h20M12 2c-6 5-6 15 0 20 6-5 6-15 0-20"
        }
        "logout" => "M11 3H4v18h7m-1-9h11m-4-4 4 4-4 4",
        "overview" => "M3 18a10 10 0 1 1 18 0H3zM12 14l5-5",
        "routes" | "routesj" => "M4 4v16m0-6c0-7 9 0 14-8m-5 0h5v5M4 16h15m-4-4 4 4-4 4",
        "firewall" | "nftables" | "iptables" => "M2 4h20v16H2zM2 9h20M2 15h20M8 4v5m8 0v6m-8 0v5",
        "logs" | "syslog" | "dmesg" => "M5 2h14v20H5zM8 7h8m-8 5h8m-8 5h5",
        "processes" | "cpu" => {
            "M5 5h14v14H5zM9 9h6v6H9zM9 2v3m6-3v3m-6 14v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3"
        }
        "realtime" => "M3 3v17h18M6 15l4-6 4 4 6-8",
        "wireless" | "channel_analysis" => "M2 8q10-9 20 0M5 12q7-6 14 0M8 16q4-3 8 0M12 19v1",
        "search" => "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0m-2 5 6 6",
        "moon" => "M21 14A10 10 0 0 1 10 3a9.3 9.3 0 1 0 11 11Z",
        "sun" => {
            "M12 1v2m0 18v2M1 12h2m18 0h2M4 4l2 2m12 12 2 2M4 20l2-2M18 6l2-2M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0"
        }
        "menu" => "M3 6h18M3 12h18M3 18h18",
        "panel" => "M3 3h18v18H3zM9 4v16m8-11-3 3 3 3",
        "close" => "M5 5l14 14M5 19 19 5",
        "eye" => "M1 12Q12-4 23 12Q12 28 1 12ZM16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0",
        "router" => "M3 14h18v6H3zM6 17h1m2 0h1m2-3v-4M9 8q3-3 6 0M6 5q6-6 12 0",
        "refresh" => "M21 4v6h-6m6 0a9 9 0 1 0-1 7",
        "traffic" => "M7 20V4m-5 5 5-5 5 5m5-5v16m-5-5 5 5 5-5",
        "memory" => "M2 6h20v12H2zM6 3v3m4-3v3m4-3v3m4-3v3M6 18v3m4-3v3m4-3v3m4-3v3M6 11h4m4 0h4",
        "clients" => {
            "M14 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0M2 21v-2q0-5 8-5t8 5v2M18 4q5 3 0 6m2 4q3 1 3 5"
        }
        "topology" => "M9 2h6v5H9zM2 16h7v5H2zM15 16h7v5h-7zM12 7v5m-7 4v-4h14v4",
        "ports" => "M2 5h20v14H2zM6 9h12m-12 5h1m3 0h1m3 0h1m3 0h1",
        "device" => "M3 4h18v13H3zM8 21h8m-4-4v4",
        "phone" => "M6 2h12v20H6zM11 19h2",
        _ => "M4 4h16v16H4zM8 9h8m-8 5h5",
    };
    format!(
        r#"<svg class="lx-icon" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="{drawing}"/></svg>"#
    )
}
