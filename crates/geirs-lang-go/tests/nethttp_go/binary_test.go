// Behavior of the generated client (binary-and-text-responses fixture):
// streamed binary bodies, text bodies, response headers.

package __PKG__

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestBinaryBodiesStream(t *testing.T) {
	var gotType string
	var gotBody []byte
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotType = r.Header.Get("Content-Type")
		gotBody, _ = io.ReadAll(r.Body)
		w.Header().Set("Content-Type", "application/zip")
		_, _ = io.WriteString(w, "PK\x05\x06")
	}))
	defer srv.Close()
	c, err := NewClient(srv.URL)
	if err != nil {
		t.Fatal(err)
	}
	rc, err := c.ExportZip(context.Background(), strings.NewReader("raw"))
	if err != nil {
		t.Fatal(err)
	}
	data, err := io.ReadAll(rc)
	if err != nil {
		t.Fatal(err)
	}
	if err := rc.Close(); err != nil {
		t.Fatal(err)
	}
	if string(data) != "PK\x05\x06" || string(gotBody) != "raw" || gotType != "application/octet-stream" {
		t.Fatalf("response %q, request %q (%s)", data, gotBody, gotType)
	}
	// A nil reader sends no body.
	rc, err = c.ExportZip(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	_ = rc.Close()
	if len(gotBody) != 0 || gotType != "" {
		t.Fatalf("request %q (%s)", gotBody, gotType)
	}
}

func TestTextBodiesAndHeaders(t *testing.T) {
	var gotType, gotBody string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		b, _ := io.ReadAll(r.Body)
		gotBody, gotType = string(b), r.Header.Get("Content-Type")
		if r.Method == http.MethodGet {
			w.Header().Set("Content-Type", "text/csv")
			w.Header().Set("X-Rate-Limit", "10")
			_, _ = io.WriteString(w, "a,b\n")
			return
		}
		w.WriteHeader(http.StatusNoContent)
	}))
	defer srv.Close()
	c, err := NewClient(srv.URL)
	if err != nil {
		t.Fatal(err)
	}
	res, err := c.ExportCsv(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if res.Status200 == nil || *res.Status200 != "a,b\n" || res.Header.Get("X-Rate-Limit") != "10" {
		t.Fatalf("result %#v", res)
	}
	note := "# Title\n"
	put, err := c.PutNote(context.Background(), &note)
	if err != nil {
		t.Fatal(err)
	}
	if put.StatusCode != 204 || put.Status200 != nil || gotBody != note || gotType != "text/markdown" {
		t.Fatalf("result %#v, request %q (%s)", put, gotBody, gotType)
	}
}
