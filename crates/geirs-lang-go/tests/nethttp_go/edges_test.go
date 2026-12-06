// Behavior of the generated client (tests/nethttp_specs/edges.yaml), in
// both nullable modes: escaped arguments, nullable arrays, union
// parameters, mutual-TLS-only alternatives, nullable responses, inline
// multipart bodies with files, form models, raw bytes parts.

package __PKG__

import (
	"context"
	"errors"
	"io"
	"mime"
	"mime/multipart"
	"net/http"
	"net/http/httptest"
	"net/url"
	"testing"
	"time"
)

type exchange struct {
	status int
	body   string
	header map[string]string
	req    *http.Request
	parts  []*multipart.Part
	data   map[string][]byte
	form   url.Values
}

func edgeServer(t *testing.T, x *exchange) string {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		x.req = r
		x.parts, x.data, x.form = nil, map[string][]byte{}, nil
		ct, params, _ := mime.ParseMediaType(r.Header.Get("Content-Type"))
		switch ct {
		case "multipart/form-data":
			mr := multipart.NewReader(r.Body, params["boundary"])
			for {
				p, err := mr.NextPart()
				if err != nil {
					break
				}
				data, _ := io.ReadAll(p)
				x.parts = append(x.parts, p)
				x.data[p.FormName()] = append(x.data[p.FormName()], data...)
			}
		case "application/x-www-form-urlencoded":
			_ = r.ParseForm()
			x.form = r.PostForm
		}
		for k, v := range x.header {
			w.Header().Set(k, v)
		}
		if x.body != "" {
			w.Header().Set("Content-Type", "application/json")
		}
		w.WriteHeader(x.status)
		_, _ = io.WriteString(w, x.body)
	}))
	t.Cleanup(srv.Close)
	return srv.URL
}

func TestArgumentsAndParameterShapes(t *testing.T) {
	x := &exchange{status: 201, body: `{"a":"x"}`}
	c, err := NewClient(edgeServer(t, x))
	if err != nil {
		t.Fatal(err)
	}
	one, two := int64(1), int64(2)
	when := time.Date(2024, 1, 2, 3, 4, 5, 0, time.FixedZone("", 2*3600))
	s := "x y"
	date := Date{Year: 2024, Month: time.March, Day: 9}
	res, err := c.GetThing(context.Background(), GetThingTypeB, "https://e.x/?a=1", when, []*int64{&one, nil, &two},
		&GetThingParams2{Shape: &Shape{String: &s}, When: &date})
	if err != nil {
		t.Fatal(err)
	}
	if res == nil || res.A == nil || *res.A != "x" {
		t.Fatalf("result %#v", res)
	}
	q := x.req.URL.Query()
	if x.req.URL.Path != "/things/b" || q.Get("url") != "https://e.x/?a=1" || q.Get("ids") != "1,2" || q.Get("shape") != `"x y"` {
		t.Fatalf("request %s", x.req.URL)
	}
	if x.req.Header.Get("ctx") != "2024-01-02T03:04:05+02:00" {
		t.Fatalf("ctx header %q", x.req.Header.Get("ctx"))
	}
	if cookie, err := x.req.Cookie("when"); err != nil || cookie.Value != "2024-03-09" {
		t.Fatalf("cookie %v %v", cookie, err)
	}
	// Mutual TLS (configured on the HTTP client) counts as satisfied:
	// nothing is sent, the call is not refused.
	if x.req.URL.Query().Has("key") {
		t.Fatal("no API key was configured")
	}
	// A nil required nullable array is left out; a null 2XX body is nil.
	x.body = "null"
	res, err = c.GetThing(context.Background(), GetThingTypeA, "u", when, nil, nil)
	if err != nil || res != nil {
		t.Fatalf("expected a nil result, got %#v, %v", res, err)
	}
	if x.req.URL.Query().Has("ids") {
		t.Fatalf("query %q", x.req.URL.RawQuery)
	}
	// The API key alternative applies when configured.
	c, err = NewClient(c.baseURL, WithAPIKey("key_query", "k"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := c.GetThing(context.Background(), GetThingTypeA, "u", when, nil, nil); err != nil {
		t.Fatal(err)
	}
	if x.req.URL.Query().Get("key") != "k" {
		t.Fatalf("query %q", x.req.URL.RawQuery)
	}
	// `default` covers the error statuses, with its body parsed.
	*x = exchange{status: 500, body: `{"title":"boom"}`}
	_, err = c.GetThing(context.Background(), GetThingTypeA, "u", when, nil, nil)
	var apiErr *APIError
	if !errors.As(err, &apiErr) {
		t.Fatalf("expected an APIError, got %v", err)
	}
	if p, ok := apiErr.Parsed.(Problem); !ok || *p.Title != "boom" {
		t.Fatalf("Parsed %#v", apiErr.Parsed)
	}
}

func TestInlineMultipartWithFiles(t *testing.T) {
	x := &exchange{status: 204}
	c, err := NewClient(edgeServer(t, x))
	if err != nil {
		t.Fatal(err)
	}
	note := "hello"
	when := time.Date(2024, 1, 2, 3, 4, 5, 0, time.UTC)
	err = c.Upload(context.Background(), UploadBody{
		File: FileUpload{Data: []byte("abc"), FileName: `a "b".txt`},
		Note: &note,
		When: &when,
		Tags: []string{"x", "y"},
	})
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, p := range x.parts {
		names = append(names, p.FormName())
	}
	if len(names) != 5 || names[0] != "file" || names[4] != "tags" {
		t.Fatalf("parts %v", names)
	}
	file := x.parts[0]
	if file.FileName() != `a "b".txt` || file.Header.Get("Content-Type") != "application/octet-stream" || string(x.data["file"]) != "abc" {
		t.Fatalf("file part %v %q", file.Header, x.data["file"])
	}
	if string(x.data["note"]) != "hello" || string(x.data["when"]) != "2024-01-02T03:04:05Z" || string(x.data["tags"]) != "xy" {
		t.Fatalf("parts %q", x.data)
	}
}

func TestFormModelsAndRawBytes(t *testing.T) {
	x := &exchange{status: 200, header: map[string]string{"Content-Type": "text/plain"}}
	c, err := NewClient(edgeServer(t, x))
	if err != nil {
		t.Fatal(err)
	}
	name := "n"
	level := int64(3)
	flags := []bool{true, false}
	got, err := c.PutSettings(context.Background(), Settings{Name: __NAME_VALUE__, Level: &level, Flags: &flags})
	if err != nil {
		t.Fatal(err)
	}
	if got != "" {
		t.Fatalf("text %q", got)
	}
	if x.form.Get("name") != "n" || x.form.Get("level") != "3" || len(x.form["flags"]) != 2 || x.form["flags"][1] != "false" {
		t.Fatalf("form %v", x.form)
	}
	data := []byte{0, 1, 2}
	label := "l"
	if _, err := c.PutSettingsMultipart(context.Background(), Blob{Data: &data, Label: &label}); err != nil {
		t.Fatal(err)
	}
	if string(x.data["data"]) != "\x00\x01\x02" || string(x.data["label"]) != "l" {
		t.Fatalf("parts %q", x.data)
	}
	// A declared success header without a body: a result struct.
	*x = exchange{status: 201, header: map[string]string{"Location": "/blobs/1"}}
	res, err := c.PostBlob(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	if res.StatusCode != 201 || res.Header.Get("Location") != "/blobs/1" {
		t.Fatalf("result %#v", res)
	}
}
