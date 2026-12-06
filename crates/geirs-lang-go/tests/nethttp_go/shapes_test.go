// Behavior of the generated client (client-shapes fixture): errors,
// result structs, optional parameters and bodies, basic auth, header
// parameters against default and per-call headers.

package __PKG__

import (
	"context"
	"encoding/json/v2"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
)

type canned struct {
	status      int
	contentType string
	body        string
	header      map[string]string
	req         *http.Request
	reqBody     []byte
}

func serve(t *testing.T, c *canned) string {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		c.req = r
		c.reqBody, _ = io.ReadAll(r.Body)
		for k, v := range c.header {
			w.Header().Set(k, v)
		}
		if c.contentType != "" {
			w.Header().Set("Content-Type", c.contentType)
		}
		w.WriteHeader(c.status)
		_, _ = io.WriteString(w, c.body)
	}))
	t.Cleanup(srv.Close)
	return srv.URL
}

func TestDocumentedErrorsAreParsedPerStatus(t *testing.T) {
	c := &canned{status: 409, contentType: "application/json", body: `{"f1":"a","f8":"h"}`}
	client, err := NewClient(serve(t, c))
	if err != nil {
		t.Fatal(err)
	}
	_, err = client.MultiSuccess(context.Background(), nil)
	var apiErr *APIError
	if !errors.As(err, &apiErr) {
		t.Fatalf("expected an APIError, got %v", err)
	}
	big, ok := apiErr.Parsed.(Big)
	if !ok || apiErr.StatusCode != 409 || big.F1 == nil || *big.F1 != "a" {
		t.Fatalf("Parsed is %#v (status %d)", apiErr.Parsed, apiErr.StatusCode)
	}
	if string(apiErr.Body) != c.body {
		t.Fatalf("Body is %q", apiErr.Body)
	}

	*c = canned{status: 503, contentType: "text/plain", body: "busy"}
	_, err = client.MultiSuccess(context.Background(), nil)
	if !errors.As(err, &apiErr) || apiErr.Parsed != "busy" {
		t.Fatalf("expected a text error body, got %v", err)
	}

	// A 4XX body that does not decode: still a status error, unparsed.
	*c = canned{status: 422, contentType: "application/json", body: `[1]`}
	_, err = client.MultiSuccess(context.Background(), nil)
	if !errors.As(err, &apiErr) || apiErr.StatusCode != 422 || apiErr.Parsed != nil {
		t.Fatalf("expected an unparsed APIError, got %v", err)
	}

	// A success body that does not decode.
	*c = canned{status: 200, contentType: "application/json", body: `{"name": 3}`}
	_, err = client.MultiSuccess(context.Background(), nil)
	var decErr *DecodeError
	if !errors.As(err, &decErr) || decErr.StatusCode != 200 || errors.Unwrap(err) == nil {
		t.Fatalf("expected a DecodeError, got %v", err)
	}
	var typeErr *json.SemanticError
	if !errors.As(err, &typeErr) {
		t.Fatalf("the decoder's error is wrapped: %v", err)
	}
}

func TestResultStructCarriesStatusAndHeaders(t *testing.T) {
	c := &canned{status: 200, contentType: "application/json", body: `{"name":"done"}`, header: map[string]string{"X-Mode": "fast"}}
	client, err := NewClient(serve(t, c))
	if err != nil {
		t.Fatal(err)
	}
	name := "n"
	res, err := client.MultiSuccess(context.Background(), &Small{Name: &name})
	if err != nil {
		t.Fatal(err)
	}
	if res.StatusCode != 200 || res.Header.Get("X-Mode") != "fast" || res.Status200 == nil || *res.Status200.Name != "done" || res.Status202 != nil {
		t.Fatalf("result %#v", res)
	}
	if c.req.Header.Get("Content-Type") != "application/json" || string(c.reqBody) != `{"name":"n"}` {
		t.Fatalf("request body %q (%s)", c.reqBody, c.req.Header.Get("Content-Type"))
	}
	*c = canned{status: 204}
	res, err = client.MultiSuccess(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	if res.StatusCode != 204 || res.Status200 != nil || res.Status202 != nil {
		t.Fatalf("result %#v", res)
	}
	if len(c.reqBody) != 0 || c.req.Header.Get("Content-Type") != "" {
		t.Fatal("a nil optional body sends nothing")
	}
}

func TestNilParamsAndOptionalValues(t *testing.T) {
	c := &canned{status: 204}
	client, err := NewClient(serve(t, c))
	if err != nil {
		t.Fatal(err)
	}
	if err := client.QueryStyles(context.Background(), nil, nil); err != nil {
		t.Fatal(err)
	}
	if c.req.URL.RawQuery != "" {
		t.Fatalf("query %q", c.req.URL.RawQuery)
	}
	maybe := "m"
	if err := client.QueryStyles(context.Background(), &maybe, &QueryStylesParams{Words: []string{"a b", "c"}}); err != nil {
		t.Fatal(err)
	}
	if c.req.URL.RawQuery != "words=a%20b%20c&maybe=m" {
		t.Fatalf("query %q", c.req.URL.RawQuery)
	}
	if err := client.PutOptional(context.Background(), 4, nil); err != nil {
		t.Fatal(err)
	}
	if c.req.URL.RawQuery != "id=4" || len(c.reqBody) != 0 {
		t.Fatalf("query %q, body %q", c.req.URL.RawQuery, c.reqBody)
	}
}

func TestBasicAuth(t *testing.T) {
	c := &canned{status: 200, contentType: "application/json", body: `{}`}
	url := serve(t, c)
	client, err := NewClient(url, WithBasicAuth("ana", "s3cret"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := client.ManyInputs(context.Background(), "a", 1, "1", "2", "3", "4", "t", nil); err != nil {
		t.Fatal(err)
	}
	if user, password, ok := c.req.BasicAuth(); !ok || user != "ana" || password != "s3cret" {
		t.Fatalf("basic auth %q %q %v", user, password, ok)
	}
	anonymous, err := NewClient(url)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := anonymous.ManyInputs(context.Background(), "a", 1, "1", "2", "3", "4", "t", nil); !errors.Is(err, ErrMissingCredentials) {
		t.Fatalf("expected ErrMissingCredentials, got %v", err)
	}
}

func TestHeaderParametersAndRequestOptions(t *testing.T) {
	c := &canned{status: 200, contentType: "application/json", body: `{}`}
	client, err := NewClient(serve(t, c),
		WithBasicAuth("ana", "s3cret"),
		WithDefaults(WithHeader("x-trace", "default")),
	)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	// The operation's header parameter replaces the default of that name.
	if _, err := client.ManyInputs(ctx, "a", 1, "1", "2", "3", "4", "param", nil); err != nil {
		t.Fatal(err)
	}
	if got := c.req.Header.Values("X-Trace"); len(got) != 1 || got[0] != "param" {
		t.Fatalf("X-Trace is %q", got)
	}
	// A header of the call replaces the parameter, and the basic credentials.
	if _, err := client.ManyInputs(ctx, "a", 1, "1", "2", "3", "4", "param", nil,
		WithHeader("X-TRACE", "call"), WithHeader("authorization", "Basic b3RoZXI6eA==")); err != nil {
		t.Fatal(err)
	}
	if got := c.req.Header.Values("X-Trace"); len(got) != 1 || got[0] != "call" {
		t.Fatalf("X-Trace is %q", got)
	}
	if user, _, ok := c.req.BasicAuth(); !ok || user != "other" {
		t.Fatalf("basic auth user %q %v", user, ok)
	}
	// Content-Type too, on a call that sends a body.
	c.status = http.StatusNoContent
	if err := client.PutOptional(ctx, 4, &Small{}, WithHeader("content-type", "application/merge-patch+json")); err != nil {
		t.Fatal(err)
	}
	if got := c.req.Header.Values("Content-Type"); len(got) != 1 || got[0] != "application/merge-patch+json" {
		t.Fatalf("Content-Type is %q", got)
	}
}
