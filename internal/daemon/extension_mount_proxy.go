package daemon

import (
	"bytes"
	"context"
	"encoding/base64"
	"errors"
	"io"
	"mime"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"
)

const (
	extensionKeyPlaceholder = "agenthail-key"
	extensionSigninPath     = "/_agenthail/signin.js"
	extensionInjectLimit    = 8 << 20
	authorizationTokenLimit = 8
)

var htmlHead = regexp.MustCompile(`(?i)<head(\s[^>]*)?>`)

type mountRequestKey struct{}

type mountRequest struct {
	dropAuthorization bool
	key               string
	// redact is the mount's key, replaced in every answer whether or not this
	// request carried it, since an app may keep the key and show it later.
	redact         string
	inject         bool
	frameAncestors string
}

func (d *Daemon) mountHandler(served *servedMount) http.Handler {
	return d.extensionPortHandler(func(w http.ResponseWriter, r *http.Request, dashboard *dashboardServer) {
		d.serveMount(w, r, served, dashboard)
	})
}

func (d *Daemon) serveMount(w http.ResponseWriter, r *http.Request, served *servedMount, dashboard *dashboardServer) {
	config := served.config.Load()
	if r.URL.Path == extensionSigninPath {
		serveMountSignin(w, r, config)
		return
	}
	if r.Header.Get("Upgrade") != "" && !sameOrigin(r) {
		writeAPIError(w, http.StatusForbidden, "cross_origin", "Only the mount's own pages may open a connection to it.")
		return
	}
	if r.Header.Get("Upgrade") != "" && config.key != nil {
		writeAPIError(w, http.StatusForbidden, "keyed_upgrade", "A mount with a key does not open upgraded connections such as WebSockets, since Agenthail could not keep the key out of them.")
		return
	}
	shell := d.shellOrigins(r, dashboard)
	request := mountRequest{
		dropAuthorization: d.carriesAgenthailCredential(r.Header, dashboard),
		frameAncestors:    strings.Join(shell, " "),
	}
	if config.key != nil {
		key, err := config.readKey(r.Context())
		if err != nil {
			writeAPIError(w, http.StatusBadGateway, "key_unreadable", "The key for "+config.mount.Label+" could not be read: "+err.Error())
			return
		}
		request.redact = key
		if r.Header.Get("Sec-Fetch-Site") == "same-origin" && r.Header.Get("Authorization") == "Bearer "+extensionKeyPlaceholder {
			request.key = key
		}
	}
	request.inject = config.key != nil && config.mount.Signin != "" && navigation(r) && launchedBy(r, shell)
	config.proxy.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), mountRequestKey{}, request)))
}

// A token that signs anything in to Agenthail never reaches the app, under
// any scheme, even when this request was let in by the cookie instead. A
// header with more tokens than a key needs is dropped unchecked, so it
// cannot make each request look up thousands of device tokens.
func (d *Daemon) carriesAgenthailCredential(header http.Header, dashboard *dashboardServer) bool {
	var tokens []string
	for _, value := range header.Values("Authorization") {
		tokens = append(tokens, authorizationTokens(value)...)
		if len(tokens) > authorizationTokenLimit {
			return true
		}
	}
	for _, token := range tokens {
		if d.agenthailCredential(token, dashboard) {
			return true
		}
	}
	return false
}

func authorizationTokens(value string) []string {
	tokens := strings.Fields(value)
	if len(tokens) == 2 && strings.EqualFold(tokens[0], "Basic") {
		if decoded, err := base64.StdEncoding.DecodeString(tokens[1]); err == nil {
			user, password, _ := strings.Cut(string(decoded), ":")
			tokens = append(tokens, user, password)
		}
	}
	return slices.DeleteFunc(tokens, func(token string) bool { return token == "" })
}

func (d *Daemon) agenthailCredential(token string, dashboard *dashboardServer) bool {
	if constantTokenEqual(token, dashboard.token) {
		return true
	}
	_, err := d.Registry.AuthenticateDevice(token, "")
	return err == nil
}

func serveMountSignin(w http.ResponseWriter, r *http.Request, config *mountConfig) {
	file, ok := "", false
	if config.key != nil && config.mount.Signin != "" {
		file, ok = config.ext.Asset(strings.TrimPrefix(config.mount.Signin, "/"))
	}
	if !ok {
		writeAPIError(w, http.StatusNotFound, "not_found", "This mount has no sign-in script.")
		return
	}
	data, err := os.ReadFile(file)
	if err != nil {
		writeAPIError(w, http.StatusNotFound, "not_found", "The sign-in script could not be read.")
		return
	}
	w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	_, _ = w.Write(data)
}

// shellOrigins are the dashboard origins on the host the browser used: the
// only pages that may frame a mount.
func (d *Daemon) shellOrigins(r *http.Request, dashboard *dashboardServer) []string {
	host, _, err := net.SplitHostPort(r.Host)
	if err != nil {
		host = r.Host
	}
	origins := []string{}
	if _, port, err := net.SplitHostPort(dashboard.listen); err == nil {
		origins = append(origins, "http://"+net.JoinHostPort(host, port))
	}
	d.extensions.mounts.mu.Lock()
	remotePort := d.extensions.mounts.remotePort
	d.extensions.mounts.mu.Unlock()
	if remotePort != 0 {
		origins = append(origins, "https://"+net.JoinHostPort(host, strconv.Itoa(remotePort)))
	}
	return origins
}

func navigation(r *http.Request) bool {
	dest := r.Header.Get("Sec-Fetch-Dest")
	return r.Method == http.MethodGet && (dest == "document" || dest == "iframe")
}

func launchedBy(r *http.Request, shell []string) bool {
	switch r.Header.Get("Sec-Fetch-Site") {
	case "none", "same-origin":
		return true
	case "same-site":
		referer, err := url.Parse(r.Header.Get("Referer"))
		if err != nil || referer.Host == "" {
			return false
		}
		origin := referer.Scheme + "://" + referer.Host
		for _, allowed := range shell {
			if origin == allowed {
				return true
			}
		}
	}
	return false
}

func mountCookiePrefix(id, name string) string { return "ah_" + id + "_" + name + "_" }

func (d *Daemon) mountProxy(config *mountConfig) http.Handler {
	upstream, _ := url.Parse(config.mount.Upstream)
	origin := upstream.Scheme + "://" + upstream.Host
	jar := mountCookiePrefix(config.ext.ID, config.mount.Name)
	return &httputil.ReverseProxy{
		Rewrite: func(pr *httputil.ProxyRequest) {
			request, _ := pr.In.Context().Value(mountRequestKey{}).(mountRequest)
			pr.SetURL(upstream)
			out := pr.Out.Header
			out.Del("Referer")
			if out.Get("Origin") != "" {
				out.Set("Origin", origin)
			}
			out.Del("Cookie")
			var kept []string
			for _, cookie := range pr.In.Cookies() {
				if name, ok := strings.CutPrefix(cookie.Name, jar); ok && name != "" {
					kept = append(kept, name+"="+cookie.Value)
				}
			}
			if len(kept) > 0 {
				out.Set("Cookie", strings.Join(kept, "; "))
			}
			if request.dropAuthorization {
				out.Del("Authorization")
			}
			if request.key != "" {
				out.Set("Authorization", config.mount.Authorization(request.key))
			}
			if request.redact != "" {
				out.Set("Accept-Encoding", "identity")
			}
			if request.inject {
				for _, name := range []string{"If-None-Match", "If-Modified-Since", "If-Range", "Range"} {
					out.Del(name)
				}
			}
		},
		FlushInterval: -1,
		ErrorLog:      d.log,
		ModifyResponse: func(resp *http.Response) error {
			request, _ := resp.Request.Context().Value(mountRequestKey{}).(mountRequest)
			rewriteMountHeaders(resp.Header, origin, jar, request.frameAncestors)
			if request.redact != "" {
				if err := redactMountResponse(resp, request.redact); err != nil {
					return err
				}
			}
			// A page the browser kept from before a key was named would come
			// back as a 304 without the sign-in script, forever.
			if config.mount.Signin != "" && htmlResponse(resp.Header) {
				resp.Header.Set("Cache-Control", "no-store")
				resp.Header.Del("ETag")
				resp.Header.Del("Last-Modified")
			}
			if request.inject && resp.StatusCode == http.StatusOK {
				return injectSignin(resp)
			}
			return nil
		},
		ErrorHandler: func(w http.ResponseWriter, r *http.Request, err error) {
			writeAPIError(w, http.StatusBadGateway, "upstream_unreachable", config.mount.Label+" at "+upstream.Host+" did not answer: "+err.Error())
		},
	}
}

// The transport decodes gzip it asked for itself; an answer still encoded
// could carry the key where redaction cannot see it, so it is refused.
func redactMountResponse(resp *http.Response, key string) error {
	for name, values := range resp.Header {
		for i, value := range values {
			values[i] = redactKey(value, key)
		}
		resp.Header[name] = values
	}
	if encoding := resp.Header.Get("Content-Encoding"); encoding != "" && !strings.EqualFold(encoding, "identity") {
		return errors.New("it answered in a content encoding Agenthail does not pass on while the mount has a key")
	}
	if resp.StatusCode == http.StatusSwitchingProtocols {
		return errors.New("it switched protocols, which a mount with a key does not pass on")
	}
	resp.Body = newRedactingBody(resp.Body, key)
	resp.ContentLength = -1
	resp.Header.Del("Content-Length")
	return nil
}

func rewriteMountHeaders(header http.Header, origin, jar, frameAncestors string) {
	for name := range header {
		if strings.HasPrefix(strings.ToLower(name), "access-control-") {
			header.Del(name)
		}
	}
	header.Del("X-Frame-Options")
	policies := header.Values("Content-Security-Policy")
	header.Del("Content-Security-Policy")
	for _, policy := range policies {
		var kept []string
		for _, directive := range strings.Split(policy, ";") {
			if directive = strings.TrimSpace(directive); directive != "" && !strings.HasPrefix(strings.ToLower(directive), "frame-ancestors") {
				kept = append(kept, directive)
			}
		}
		if len(kept) > 0 {
			header.Add("Content-Security-Policy", strings.Join(kept, "; "))
		}
	}
	header.Add("Content-Security-Policy", "frame-ancestors 'self' "+frameAncestors)
	if location := header.Get("Location"); location != "" {
		if target, err := url.Parse(location); err == nil && target.IsAbs() && target.Scheme+"://"+target.Host == origin {
			target.Scheme, target.Host, target.User = "", "", nil
			header.Set("Location", target.String())
		}
	}
	cookies := header.Values("Set-Cookie")
	header.Del("Set-Cookie")
	for _, cookie := range cookies {
		parts := strings.Split(cookie, ";")
		kept := []string{jar + strings.TrimSpace(parts[0])}
		for _, attribute := range parts[1:] {
			if attribute = strings.TrimSpace(attribute); attribute != "" && !strings.HasPrefix(strings.ToLower(attribute), "domain=") {
				kept = append(kept, attribute)
			}
		}
		header.Add("Set-Cookie", strings.Join(kept, "; "))
	}
}

func htmlResponse(header http.Header) bool {
	kind, _, err := mime.ParseMediaType(header.Get("Content-Type"))
	return err == nil && kind == "text/html"
}

func injectSignin(resp *http.Response) error {
	kind, params, err := mime.ParseMediaType(resp.Header.Get("Content-Type"))
	if err != nil || kind != "text/html" || (params["charset"] != "" && !strings.EqualFold(params["charset"], "utf-8")) {
		return nil
	}
	if encoding := resp.Header.Get("Content-Encoding"); encoding != "" && encoding != "identity" {
		return nil
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, extensionInjectLimit+1))
	if err != nil {
		return err
	}
	if len(body) > extensionInjectLimit || !utf8.Valid(body) || bytes.IndexByte(body, 0) >= 0 {
		resp.Body = struct {
			io.Reader
			io.Closer
		}{io.MultiReader(bytes.NewReader(body), resp.Body), resp.Body}
		return nil
	}
	_ = resp.Body.Close()
	tag := []byte(`<script src="` + extensionSigninPath + `"></script>`)
	if at := htmlHead.FindIndex(body); at != nil {
		body = append(body[:at[1]:at[1]], append(tag, body[at[1]:]...)...)
	} else {
		body = append(tag, body...)
	}
	resp.Body = io.NopCloser(bytes.NewReader(body))
	resp.ContentLength = int64(len(body))
	resp.Header.Set("Content-Length", strconv.Itoa(len(body)))
	resp.Header.Set("Content-Type", "text/html; charset=utf-8")
	return nil
}
