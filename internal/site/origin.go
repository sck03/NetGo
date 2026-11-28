package site

import (
	"errors"
	"net"
	"net/netip"
	"net/url"
	"strconv"
	"strings"

	"golang.org/x/net/idna"
)

// HTTPSOrigin compares browser origins without rewriting the stored TLS/site
// identity. Paths, credentials and query strings are never accepted as origins.
func HTTPSOrigin(value string) (string, error) {
	u, err := url.Parse(value)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" || u.User != nil || u.RawQuery != "" || u.ForceQuery || u.Fragment != "" || strings.Contains(value, "#") || u.Path != "" || strings.HasSuffix(u.Host, ":") {
		return "", errors.New("origin must be an HTTPS authority")
	}
	host := strings.ToLower(u.Hostname())
	if ip, e := netip.ParseAddr(host); e == nil {
		if ip.Zone() != "" {
			return "", errors.New("origin must not contain an IPv6 zone")
		}
		host = ip.String()
	} else if host, err = idna.Lookup.ToASCII(host); err != nil {
		return "", errors.New("invalid HTTPS origin host")
	}
	port := 443
	if u.Port() != "" {
		port, err = strconv.Atoi(u.Port())
		if err != nil || port < 1 || port > 65535 {
			return "", errors.New("invalid HTTPS origin port")
		}
	}
	if port != 443 {
		host = net.JoinHostPort(host, strconv.Itoa(port))
	} else if strings.Contains(host, ":") {
		host = "[" + host + "]"
	}
	return "https://" + host, nil
}
