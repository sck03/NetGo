package site

import "testing"

func TestHTTPSOrigin(t *testing.T) {
	for value, want := range map[string]string{
		"https://SITE.EXAMPLE:443":   "https://site.example",
		"https://site.example:10443": "https://site.example:10443",
		"https://[2001:0db8::1]:443": "https://[2001:db8::1]",
		"https://bücher.example":     "https://xn--bcher-kva.example",
	} {
		got, err := HTTPSOrigin(value)
		if err != nil || got != want {
			t.Fatalf("%q: %q %v", value, got, err)
		}
	}
	for _, value := range []string{"null", "http://site.example", "https://site.example/", "https://user@site.example", "https://site.example?", "https://site.example#", "https://site.example:0", "https://site.example:65536", "https://site.example https://other.example"} {
		if _, err := HTTPSOrigin(value); err == nil {
			t.Fatalf("accepted %q", value)
		}
	}
}
