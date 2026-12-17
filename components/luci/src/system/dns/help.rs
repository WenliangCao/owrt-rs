//! Fixed English catalog keys and safe inline fragments from the
//! installed DNS page. Interpolate only these constants, never user data.
use super::super::render::description;
use super::Page;

pub(super) fn copy(page: &Page, label: &str) -> String {
    fragments(description(page.lang.tr(label)))
}

fn fragments(mut text: String) -> String {
    if text.contains('{') {
        for (key, value) in [
            ("{etc_hosts}", "<code>/etc/hosts</code>"),
            ("{localhost_v6}", "<code>::1</code>"),
            ("{loopback_slash_8_v4}", "<code>127.0.0.0/8</code>"),
            ("{not_found}", "<code>Not found</code>"),
            ("{nxdomain}", "<code>NXDOMAIN</code>"),
            (
                "{rfc_1918_link}",
                "<a href=\"https://www.rfc-editor.org/rfc/rfc1918\">RFC1918</a>",
            ),
            (
                "{rfc_4193_link}",
                "<a href=\"https://www.rfc-editor.org/rfc/rfc4193\">RFC4193</a>",
            ),
            (
                "{rfc_4291_link}",
                "<a href=\"https://www.rfc-editor.org/rfc/rfc4291\">RFC4291</a>",
            ),
            (
                "{rfc_6303_link}",
                "<a href=\"https://www.rfc-editor.org/rfc/rfc6303\">RFC6303</a>",
            ),
            ("{reverse_arpa}", "<code>*.IN-ADDR.ARPA,*.IP6.ARPA</code>"),
            ("{servers_file_entry01}", "<code>server=1.2.3.4</code>"),
            (
                "{servers_file_entry02}",
                "<code>server=/domain/1.2.3.4</code>",
            ),
            ("{code_syntax}", "<code>/fqdn[/fqdn…]/[ipaddr]</code>"),
            ("{example_nx}", "<code>/example.com/</code>"),
            ("{any_domain}", "<code>/#/</code>"),
            ("{example_null}", "<code>/example.com/#</code>"),
            ("{null_addr}", "<code>NULL</code>"),
            ("{null_ipv4}", "<code>0.0.0.0</code>"),
            ("{null_ipv6}", "<code>::</code>"),
            ("{example_com}", "<code>example.com</code>"),
        ] {
            if text.contains(key) {
                text = text.replace(key, value);
            }
        }
    }
    text
}

pub(super) fn help(page: &Page, key: &str) -> String {
    match key{
        "local"=>copy(page,"Never forward these matching domains or subdomains; resolve from DHCP or hosts files only."),
        "domain"=>copy(page,"Local domain suffix appended to DHCP names and hosts file entries."),
        "expandhosts"=>copy(page,"Add local domain suffix to names served from hosts files."),
        "address"=>[copy(page,"Resolve specified FQDNs to an IP."),"<br>".into(),copy(page,"Syntax: {code_syntax}."),"<br>".into(),fragments(description(page.lang.context("{example_nx} returns {nxdomain}.","hint: <code>/example.com/</code> returns <code>NXDOMAIN</code>."))),"<br>".into(),fragments(description(page.lang.context("{any_domain} matches any domain (and returns {nxdomain}).","hint: <code>/#/</code> matches any domain (and returns NXDOMAIN)."))),"<br>".into(),fragments(description(page.lang.context("{example_null} returns {null_addr} addresses ({null_ipv4}, {null_ipv6}) for {example_com} and its subdomains.","hint: <code>/example.com/#</code> returns NULL addresses (<code>0.0.0.0</code>, <code>::</code>) for example.com and its subdomains.")))].concat(),
        "allservers"=>[copy(page,"Query all available upstream resolvers.")," ".into(),copy(page,"First answer wins.")].concat(),
        "cache_rr"=>[copy(page,"By default, dnsmasq caches A, AAAA, CNAME and SRV DNS record types."),"<br>".into(),copy(page,"This option adds additional record types to the cache.")].concat(),
        "nonwildcard"=>copy(page,"Bind only to configured interface addresses, instead of the wildcard address."),
        "interface"=>copy(page,"Listen only on the specified interfaces, and loopback if not excluded explicitly."),
        "listen_address"=>copy(page,"Listen only on the specified addresses."),
        "notinterface"=>copy(page,"Do not listen on the specified interfaces."),
        "port"=>copy(page,"Listening port for inbound DNS queries."),
        "queryport"=>copy(page,"Fixed source port for outbound DNS queries."),
        "minport"=>[copy(page,"Min valid value %s.").replace("%s","<code>1024</code>")," ".into(),copy(page,"Useful for systems behind firewalls.")].concat(),
        "maxport"=>[copy(page,"Max valid value %s.").replace("%s","<code>65535</code>")," ".into(),copy(page,"Useful for systems behind firewalls.")].concat(),
        "dnssec"=>copy(page,"Validate DNS replies and cache DNSSEC data, requires upstream to support DNSSEC."),
        "dnsseccheckunsigned"=>copy(page,"Verify unsigned domain responses really come from unsigned domains."),
        "domainneeded"=>[copy(page,"Never forward DNS queries which lack dots or domain parts."),"<br>".into(),copy(page,"Names not in {etc_hosts} are answered {not_found}.")].concat(),
        "rebind_protection"=>[copy(page,"Discard upstream responses containing {rfc_1918_link} addresses."),"<br>".into(),copy(page,"Discard also upstream responses containing {rfc_4193_link}, Link-Local and private IPv4-Mapped {rfc_4291_link} IPv6 Addresses.")].concat(),
        "rebind_localhost"=>copy(page,"Exempt {loopback_slash_8_v4} and {localhost_v6} from rebinding checks, e.g. for <abbr title=\"Real-time Block List\">RBL</abbr> services."),
        "rebind_domain"=>copy(page,"List of domains to allow {rfc_1918_link} responses for."),
        "localservice"=>copy(page,"Accept DNS queries only from hosts whose address is on a local subnet."),
        "boguspriv"=>copy(page,"Reject reverse lookups to {rfc_6303_link} IP ranges ({reverse_arpa}) not in {etc_hosts}."),
        "filterwin2k"=>[copy(page,"Filters SRV/SOA service discovery, to avoid triggering dial-on-demand links."),"<br>".into(),copy(page,"May prevent VoIP or other services from working.")].concat(),
        "filter_aaaa"=>[copy(page,"Remove IPv6 addresses from the results and only return IPv4 addresses."),"<br>".into(),copy(page,"Can be useful if ISP has IPv6 nameservers but does not provide IPv6 routing.")].concat(),
        "filter_a"=>copy(page,"Remove IPv4 addresses from the results and only return IPv6 addresses."),
        "filter_rr"=>copy(page,"Removes records of the specified type(s) from answers."),
        "localise_queries"=>[copy(page,"Limit response records (from {etc_hosts}) to those that fall within the subnet of the querying interface."),"<br>".into(),copy(page,"This prevents unreachable IPs in subnets not accessible to you."),"<br>".into(),copy(page,"Note: IPv4 only.")].concat(),
        "nonegcache"=>copy(page,"Do not cache negative replies, e.g. for non-existent domains."),
        "bogusnxdomain"=>copy(page,"Transform replies which contain the specified addresses or subnets into {nxdomain} responses."),
        "server"=>copy(page,"Forward specific domain queries to specific upstream servers."),
        "serversfile"=>copy(page,"File listing upstream resolvers, optionally domain-specific, e.g. {servers_file_entry01}, {servers_file_entry02}."),
        "addmac"=>[copy(page,"Add the MAC address of the requestor to DNS queries which are forwarded upstream.")," <br>".into(),copy(page,"%s uses the default MAC address format encoding").replace("%s","<code>enabled</code>")," <br>".into(),copy(page,"%s uses an alternative encoding of the MAC as base64").replace("%s","<code>base64</code>")," <br>".into(),copy(page,"%s uses a human-readable encoding of hex-and-colons").replace("%s","<code>text</code>")].concat(),
        "stripmac"=>copy(page,"Remove any MAC address information already in downstream queries before forwarding upstream."),
        "addsubnet"=>[copy(page,"Add a subnet address to the DNS queries which are forwarded upstream, leaving this value empty disables the feature.")," ".into(),copy(page,"If an address is specified in the flag, it will be used, otherwise, the address of the requestor will be used.")," ".into(),copy(page,"The amount of the address forwarded depends on the prefix length parameter: 32 (128 for IPv6) forwards the whole address, zero forwards none of it but still marks the request so that no upstream nameserver will add client address information either.")," <br>".into(),copy(page,"The default (%s) is zero for both IPv4 and IPv6.").replace("%s","<code>0,0</code>")," <br>".into(),copy(page,"%s adds the /24 and /96 subnets of the requestor for IPv4 and IPv6 requestors, respectively.").replace("%s","<code>24,96</code>")," <br>".into(),copy(page,"%s adds 1.2.3.0/24 for IPv4 requestors and ::/0 for IPv6 requestors.").replace("%s","<code>1.2.3.4/24</code>")," <br>".into(),copy(page,"%s adds 1.2.3.0/24 for both IPv4 and IPv6 requestors.").replace("%s","<code>1.2.3.4/24,1.2.3.4/24</code>")].concat(),
        "stripsubnet"=>copy(page,"Remove any subnet address already present in a downstream query before forwarding it upstream."),
        "ednspacket_max"=>copy(page,"Maximum allowed size of EDNS0 UDP packets."),
        "dnsforwardmax"=>copy(page,"Maximum allowed number of concurrent DNS queries."),
        "cachesize"=>copy(page,"Number of cached DNS entries, 10000 is maximum, 0 is no caching."),
        "min_cache_ttl"=>[copy(page,"Extend short TTL values to the seconds value given when caching them. Use with caution."),copy(page," (Max 1h == 3600)")].concat(),
        "max_cache_ttl"=>copy(page,"Set a maximum seconds TTL value for entries in the cache."),
        "logqueries"=>[copy(page,"Write received DNS queries to syslog.")," ".into(),copy(page,"Dump cache on SIGUSR1, include requesting IP.")].concat(),
        "logfacility"=>copy(page,"Set log class/facility for syslog entries."),
        "resolvfile"=>copy(page,"File with upstream resolvers."),
        "strictorder"=>copy(page,"Query upstream resolvers in the order they appear in the resolv file."),
        "ignore_hosts_dir"=>[copy(page,"On: use instance specific hosts file only"),"<br>".into(),copy(page,"Off: use all files in the directory including the instance specific hosts file")].concat(),
        _=>String::new(),
    }
}
