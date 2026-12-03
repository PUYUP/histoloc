package server

import (
	"compress/gzip"
	"strings"
	"sync"

	"github.com/gin-gonic/gin"
)

// Responses leave through a tunnel over a home connection. Cloudflare compresses only towards the
// visitor, so without this the 3 MB timeline of a long project took 20 s to get to Cloudflare.

const gzipMin = 1024 // smaller answers fit in one packet anyway

var gzipPool = sync.Pool{New: func() any { w, _ := gzip.NewWriterLevel(nil, 5); return w }}

type gzipWriter struct {
	gin.ResponseWriter
	decided bool
	gz      *gzip.Writer
}

// decide looks at the headers when the first bytes arrive.
func (w *gzipWriter) decide(n int) {
	if w.decided {
		return
	}
	w.decided = true
	h := w.Header()
	if !compressible(h.Get("Content-Type")) || h.Get("Content-Encoding") != "" {
		return
	}
	h.Add("Vary", "Accept-Encoding")
	// partial answers count in bytes of the original
	if w.Status() != 200 || (n < gzipMin && h.Get("Content-Length") == "") || h.Get("Content-Range") != "" {
		return
	}
	h.Del("Content-Length")
	h.Del("Accept-Ranges")
	h.Set("Content-Encoding", "gzip")
	w.gz = gzipPool.Get().(*gzip.Writer)
	w.gz.Reset(w.ResponseWriter)
}

func (w *gzipWriter) Write(b []byte) (int, error) {
	w.decide(len(b))
	if w.gz != nil {
		return w.gz.Write(b)
	}
	return w.ResponseWriter.Write(b)
}

func (w *gzipWriter) WriteString(s string) (int, error) { return w.Write([]byte(s)) }

func (w *gzipWriter) Flush() {
	if w.gz != nil {
		_ = w.gz.Flush()
	}
	w.ResponseWriter.Flush()
}

// compressible leaves out pictures and fonts (compressed already) and the live progress stream.
func compressible(contentType string) bool {
	t, _, _ := strings.Cut(contentType, ";")
	switch strings.TrimSpace(t) {
	case "application/json", "text/html", "text/css", "text/plain", "text/javascript", "application/javascript", "image/svg+xml":
		return true
	}
	return false
}

func compress(c *gin.Context) {
	if c.Request.Method != "GET" || !strings.Contains(c.GetHeader("Accept-Encoding"), "gzip") {
		return
	}
	w := &gzipWriter{ResponseWriter: c.Writer}
	c.Writer = w
	defer func() {
		c.Writer = w.ResponseWriter
		if w.gz != nil {
			_ = w.gz.Close()
			w.gz.Reset(nil)
			gzipPool.Put(w.gz)
		}
	}()
	c.Next()
}
