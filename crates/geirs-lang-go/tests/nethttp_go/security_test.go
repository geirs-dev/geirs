// Behavior of the generated client (security-schemes fixture): options,
// credentials, editors, cookies, base URL, cancellation.

package __PKG__

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
)

type recorded struct {
	hits   int32
	last   *http.Request
	status int
}

func server(t *testing.T, rec *recorded) *httptest.Server {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		atomic.AddInt32(&rec.hits, 1)
		rec.last = r
		status := rec.status
		if status == 0 {
			status = http.StatusOK
		}
		w.WriteHeader(status)
	}))
	t.Cleanup(srv.Close)
	return srv
}

func TestMissingCredentialsSendNothing(t *testing.T) {
	var rec recorded
	srv := server(t, &rec)
	c, err := NewClient(srv.URL)
	if err != nil {
		t.Fatal(err)
	}
	err = c.UsesDefault(context.Background())
	if !errors.Is(err, ErrMissingCredentials) {
		t.Fatalf("expected ErrMissingCredentials, got %v", err)
	}
	if !strings.Contains(err.Error(), "session_cookie") {
		t.Fatalf("the error names the scheme: %v", err)
	}
	// One scheme of a two-scheme alternative is not enough either.
	c, err = NewClient(srv.URL, WithAPIKey("api_key_header", "k1"))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.BearerOrKey(context.Background()); !errors.Is(err, ErrMissingCredentials) {
		t.Fatalf("expected ErrMissingCredentials, got %v", err)
	}
	if rec.hits != 0 {
		t.Fatalf("%d requests were sent", rec.hits)
	}
	// Anonymous alternatives need nothing.
	if err := c.OptionalAuth(context.Background()); err != nil {
		t.Fatal(err)
	}
	if got := rec.last.Header.Get("Authorization"); got != "" {
		t.Fatalf("anonymous call sent %q", got)
	}
}

func TestBearerTokenAppliesToBearerAndOAuth(t *testing.T) {
	var rec recorded
	srv := server(t, &rec)
	c, err := NewClient(srv.URL, WithBearerToken("tok"))
	if err != nil {
		t.Fatal(err)
	}
	for _, call := range []func(context.Context, ...RequestOption) error{c.BearerOrKey, c.OptionalAuth, c.Scoped} {
		if err := call(context.Background()); err != nil {
			t.Fatal(err)
		}
		if got := rec.last.Header.Get("Authorization"); got != "Bearer tok" {
			t.Fatalf("Authorization is %q", got)
		}
	}
}

func TestAPIKeyNeedsAKnownScheme(t *testing.T) {
	if _, err := NewClient("http://example.com", WithAPIKey("bearer", "k")); err == nil {
		t.Fatal("bearer is not an API key scheme")
	}
	if _, err := NewClient("http://example.com", WithAPIKey("nope", "k")); err == nil {
		t.Fatal("unknown scheme accepted")
	}
}

func TestBaseURLAndOptionsAreChecked(t *testing.T) {
	for _, bad := range []string{"", "not a url", "/relative", "http://[::1"} {
		if _, err := NewClient(bad); err == nil {
			t.Fatalf("NewClient(%q) accepted", bad)
		}
	}
	if _, err := NewClient("http://example.com", WithHTTPClient(nil)); err == nil {
		t.Fatal("a nil *http.Client was accepted")
	}
	if _, err := NewClient("http://example.com", WithRequestEditor(nil)); err == nil {
		t.Fatal("a nil editor was accepted")
	}
	if _, err := NewClient("http://example.com", WithCookie("a=b", "c")); err == nil {
		t.Fatal("a bad cookie name was accepted")
	}
	// A path prefix is kept; trailing slashes are not doubled.
	var rec recorded
	srv := server(t, &rec)
	c, err := NewClient(srv.URL + "/api/v1/")
	if err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(context.Background()); err != nil {
		t.Fatal(err)
	}
	if rec.last.URL.Path != "/api/v1/public" {
		t.Fatalf("path %q", rec.last.URL.Path)
	}
}

func TestEditorsCookiesAndCredentialsTogether(t *testing.T) {
	var rec recorded
	srv := server(t, &rec)
	c, err := NewClient(srv.URL,
		WithAPIKey("session_cookie", "s1"),
		WithAPIKey("api_key_header", "k1"),
		WithAPIKey("api_key_query", "k2"),
		WithCookie("theme", "dark"),
		WithRequestEditor(func(ctx context.Context, req *http.Request) error {
			req.Header.Set("X-Trace", "t1")
			return nil
		}),
		WithRequestEditor(func(ctx context.Context, req *http.Request) error {
			// Editors run in order, after the credentials.
			if req.Header.Get("X-Trace") != "t1" {
				return errors.New("first editor did not run")
			}
			return nil
		}),
	)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.UsesDefault(context.Background()); err != nil {
		t.Fatal(err)
	}
	if got := rec.last.Header.Values("Cookie"); len(got) != 1 || got[0] != "theme=dark; session_token=s1" {
		t.Fatalf("Cookie is %q", got)
	}
	if got := rec.last.Header.Get("X-Trace"); got != "t1" {
		t.Fatalf("X-Trace is %q", got)
	}
	if err := c.BearerOrKey(context.Background()); err != nil {
		t.Fatal(err)
	}
	if rec.last.Header.Get("X-API-Key") != "k1" || rec.last.URL.Query().Get("api_key") != "k2" {
		t.Fatalf("both keys of the alternative: %v %v", rec.last.Header, rec.last.URL)
	}

	stop := errors.New("stop")
	hits := rec.hits
	c, err = NewClient(srv.URL, WithRequestEditor(func(context.Context, *http.Request) error { return stop }))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(context.Background()); !errors.Is(err, stop) {
		t.Fatalf("expected the editor's error, got %v", err)
	}
	if rec.hits != hits {
		t.Fatal("a request was sent after the editor failed")
	}
}

type countingTransport struct {
	n int
}

func (t *countingTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	t.n++
	return http.DefaultTransport.RoundTrip(req)
}

func TestInjectedHTTPClientAndContext(t *testing.T) {
	var rec recorded
	srv := server(t, &rec)
	tr := &countingTransport{}
	c, err := NewClient(srv.URL, WithHTTPClient(&http.Client{Transport: tr}))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(context.Background()); err != nil {
		t.Fatal(err)
	}
	if tr.n != 1 {
		t.Fatalf("the injected client sent %d requests", tr.n)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	err = c.NoAuth(ctx)
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("expected context.Canceled, got %v", err)
	}
	if !strings.HasPrefix(err.Error(), "no_auth: ") {
		t.Fatalf("transport errors carry the operation id: %v", err)
	}
}

func TestUndocumentedStatusIsAnAPIError(t *testing.T) {
	rec := recorded{status: http.StatusTeapot}
	srv := server(t, &rec)
	c, err := NewClient(srv.URL)
	if err != nil {
		t.Fatal(err)
	}
	err = c.NoAuth(context.Background())
	var apiErr *APIError
	if !errors.As(err, &apiErr) || apiErr.StatusCode != http.StatusTeapot || apiErr.Parsed != nil {
		t.Fatalf("expected an APIError 418 without Parsed, got %v", err)
	}
}
