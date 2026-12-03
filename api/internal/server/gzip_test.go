package server

import (
	"compress/gzip"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/gin-gonic/gin"
)

func TestCompress(t *testing.T) {
	gin.SetMode(gin.TestMode)
	long := strings.Repeat("lines of code ", 500)
	files := http.FS(fstest.MapFS{"a.js": {Data: []byte(long)}, "a.png": {Data: []byte(long)}})
	r := gin.New()
	r.Use(compress)
	r.GET("/json", func(c *gin.Context) { c.JSON(200, gin.H{"t": long}) })
	r.GET("/small", func(c *gin.Context) { c.JSON(200, gin.H{"t": 1}) })
	r.GET("/fail", func(c *gin.Context) { c.JSON(500, gin.H{"t": long}) })
	r.GET("/a.js", func(c *gin.Context) { c.FileFromFS("a.js", files) })
	r.GET("/a.png", func(c *gin.Context) { c.FileFromFS("a.png", files) })
	r.GET("/events", func(c *gin.Context) {
		c.Header("Content-Type", "text/event-stream")
		_, _ = c.Writer.WriteString("data: " + long + "\n\n")
		c.Writer.Flush()
	})
	get := func(path string, h ...string) *httptest.ResponseRecorder {
		q := httptest.NewRequest("GET", path, nil)
		for i := 0; i < len(h); i += 2 {
			q.Header.Set(h[i], h[i+1])
		}
		w := httptest.NewRecorder()
		r.ServeHTTP(w, q)
		return w
	}
	for path, want := range map[string]bool{"/json": true, "/a.js": true, "/small": false, "/fail": false, "/a.png": false, "/events": false} {
		w := get(path, "Accept-Encoding", "gzip, br")
		if got := w.Header().Get("Content-Encoding") == "gzip"; got != want {
			t.Errorf("%s: compressed = %v, want %v", path, got, want)
		}
		if !want {
			continue
		}
		if w.Header().Get("Content-Length") != "" {
			t.Errorf("%s: the length of the original was sent with the compressed body", path)
		}
		size := w.Body.Len()
		z, err := gzip.NewReader(w.Body)
		if err != nil {
			t.Fatal(err)
		}
		b, err := io.ReadAll(z)
		if err != nil || string(b) != get(path).Body.String() || size*5 > len(b) {
			t.Errorf("%s: %d bytes unpack to %d, %v", path, size, len(b), err)
		}
	}
	if w := get("/a.js", "Accept-Encoding", "gzip", "Range", "bytes=0-9"); w.Code != 206 || w.Body.String() != long[:10] {
		t.Errorf("range: %d %q", w.Code, w.Body.String())
	}
}
