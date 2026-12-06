// Per-call and default request options (security-schemes fixture): headers
// replace the client's, the operation's and the credentials' ones whatever
// their case; timeouts replace the *http.Client's, zero turns them off, and
// the context's deadline still applies.

package __PKG__

import (
	"context"
	"errors"
	"net"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"
)

type slow struct {
	delay time.Duration
	mu    sync.Mutex
	req   *http.Request
}

// last is the request the server received last.
func (s *slow) last() *http.Request {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.req
}

func slowServer(t *testing.T, s *slow) string {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		s.mu.Lock()
		s.req = r
		s.mu.Unlock()
		select {
		case <-time.After(s.delay):
		case <-r.Context().Done():
		}
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)
	return srv.URL
}

func isTimeout(err error) bool {
	var ne net.Error
	return errors.As(err, &ne) && ne.Timeout()
}

func TestCallHeadersReplaceTheClients(t *testing.T) {
	var s slow
	url := slowServer(t, &s)
	c, err := NewClient(url,
		WithDefaults(WithHeader("X-Trace", "t1"), WithHeader("X-Keep", "k")),
		WithBearerToken("b1"),
		WithAPIKey("api_key_header", "k1"),
		WithAPIKey("session_cookie", "s1"),
		WithRequestEditor(func(ctx context.Context, req *http.Request) error {
			// Editors run last and see the headers of the call.
			req.Header.Set("X-Seen", req.Header.Get("X-Trace"))
			return nil
		}),
	)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()

	// The client's default headers are sent.
	if err := c.NoAuth(ctx); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Values("X-Trace"); len(got) != 1 || got[0] != "t1" {
		t.Fatalf("X-Trace is %q", got)
	}
	if got := s.last().Header.Get("X-Keep"); got != "k" {
		t.Fatalf("X-Keep is %q", got)
	}

	// A header of the call replaces the default of the same name, whatever
	// the case; the others are kept; nil options are ignored.
	if err := c.NoAuth(ctx, WithHeader("x-trace", "t2"), nil, WithHeader("X-New", "n")); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Values("X-Trace"); len(got) != 1 || got[0] != "t2" {
		t.Fatalf("X-Trace is %q", got)
	}
	if s.last().Header.Get("X-Keep") != "k" || s.last().Header.Get("X-New") != "n" {
		t.Fatalf("headers %v", s.last().Header)
	}
	if got := s.last().Header.Get("X-Seen"); got != "t2" {
		t.Fatalf("the editor saw X-Trace %q", got)
	}

	// The last value given for a name wins.
	if err := c.NoAuth(ctx, WithHeader("X-New", "a"), WithHeader("x-NEW", "b")); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Values("X-New"); len(got) != 1 || got[0] != "b" {
		t.Fatalf("X-New is %q", got)
	}

	// The defaults are not changed by a call.
	if err := c.NoAuth(ctx); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Get("X-Trace"); got != "t1" || s.last().Header.Get("X-New") != "" {
		t.Fatalf("a call changed the defaults: %v", s.last().Header)
	}

	// The credentials' headers can be replaced for one call: Authorization,
	// an API key header, the Cookie header.
	if err := c.BearerOrKey(ctx, WithHeader("authorization", "Bearer other")); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Values("Authorization"); len(got) != 1 || got[0] != "Bearer other" {
		t.Fatalf("Authorization is %q", got)
	}
	if err := c.BearerOrKey(ctx); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Get("Authorization"); got != "Bearer b1" {
		t.Fatalf("Authorization is %q", got)
	}
	if err := c.UsesDefault(ctx, WithHeader("COOKIE", "other=1")); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Values("Cookie"); len(got) != 1 || got[0] != "other=1" {
		t.Fatalf("Cookie is %q", got)
	}

	// A default Authorization header gives way to the credentials.
	c, err = NewClient(url, WithBearerToken("b1"), WithDefaults(WithHeader("Authorization", "Bearer default")))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.BearerOrKey(ctx); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Values("Authorization"); len(got) != 1 || got[0] != "Bearer b1" {
		t.Fatalf("Authorization is %q", got)
	}
	if err := c.NoAuth(ctx); err != nil {
		t.Fatal(err)
	}
	if got := s.last().Header.Get("Authorization"); got != "Bearer default" {
		t.Fatalf("Authorization is %q", got)
	}
}

func TestCallTimeoutReplacesTheClients(t *testing.T) {
	s := slow{delay: 300 * time.Millisecond}
	url := slowServer(t, &s)
	ctx := context.Background()
	short, long := 30*time.Millisecond, 5*time.Second

	// The *http.Client's timeout applies; a call can lengthen it or turn it
	// off, and the injected client is left as it was.
	hc := &http.Client{Timeout: short}
	c, err := NewClient(url, WithHTTPClient(hc))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(ctx); !isTimeout(err) {
		t.Fatalf("expected a timeout, got %v", err)
	}
	if err := c.NoAuth(ctx, WithTimeout(long)); err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(ctx, WithTimeout(0)); err != nil {
		t.Fatal(err)
	}
	if hc.Timeout != short {
		t.Fatalf("the injected client's timeout became %v", hc.Timeout)
	}

	// The client's default timeout replaces the *http.Client's; a call
	// replaces it in turn.
	c, err = NewClient(url, WithHTTPClient(&http.Client{Timeout: long}), WithDefaults(WithTimeout(short)))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(ctx); !isTimeout(err) {
		t.Fatalf("expected the default timeout, got %v", err)
	}
	if err := c.NoAuth(ctx, WithTimeout(-1)); err != nil {
		t.Fatal(err)
	}
	c, err = NewClient(url)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.NoAuth(ctx, WithTimeout(short)); !isTimeout(err) {
		t.Fatalf("expected the call's timeout, got %v", err)
	}

	// The context's deadline still applies: the earlier one ends the call,
	// and turning the timeout off does not lift it.
	dctx, cancel := context.WithTimeout(ctx, short)
	defer cancel()
	if err := c.NoAuth(dctx, WithTimeout(long)); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("expected the context's deadline, got %v", err)
	}
	dctx, cancel = context.WithTimeout(ctx, short)
	defer cancel()
	if err := c.NoAuth(dctx, WithTimeout(0)); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("expected the context's deadline, got %v", err)
	}
}
