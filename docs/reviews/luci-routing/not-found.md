# Authenticated missing-page response

Rust LuCI previously produced an empty 404 when an authenticated request
pointed to a route absent from the current menu (for example, an uninstalled
extension). The original displays the themed 404 and names the requested
route. Keep status 404 and the existing permission decisions. Only add the
document for a GET when a session has already been restored and the menu
did not resolve the path. Explicitly denied nodes stay forbidden, anonymous misses
stay unchanged, and there is no exception trace or new file read containing
credentials.

The genuine stock 25.12.6 and OWRT-RS v0.4.1 ARM Ucode templates were evaluated
in user mode using inert header/footer and menu path fixtures. The four
English/Chinese passes verified the heading, explanation, requested logical
path and final CGI URL in order. The v0.4.1 Chinese catalogue translates the
heading, apology, and URL caption; English falls back as expected when
translations are not installed. Source reference: each image's
`usr/share/ucode/luci/template/error404.ut` and the dispatcher's 404 status.

Native host checks validate CGI headers, content structure and escaped
request path, authorized menu links, omission of denied menu links and
absence of recovery or password-state notices on the error page. Unlike
the original, do not advise deleting the Lua/Ucode dispatcher index cache,
which the Rust router does not use. Ordinary registered pages still use
the same themed frame with all existing route-specific behavior. No live
HTTP session, same-build browser, device or hardware acceptance is claimed.
