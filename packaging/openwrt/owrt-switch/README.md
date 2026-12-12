# owrt-switch

> **Build intermediate.** The released image does not install this package or its
> switch: `owrt-control-plane` places the program at its standard path (see
> [docs/RELEASE.md](../../../docs/RELEASE.md)). The switch, `boot-enable` and bind
> mounts below belong to the retired layered deployment (decision 0022).

`owrt-switch status` prints one line per Rust component (reload-config, logd,
httpd, fw4, rpcd): switch state, boot-enable, daemon pid, package version.
`enable-all` / `disable-all` run the per-component switches in dependency
order (reverse for disable); `boot-enable on|off|status` applies to all five.
Nothing is changed by the script itself; every action is one of the existing
`owrt-<name>-switch` commands.
